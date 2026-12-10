//! Interpreter for compiled Black & White 1.x challenge scripts.
//!
//! Each running script is a task with its own stack, locals and exception
//! handler stack. A task runs until it reaches a yield point: a backward
//! jump, an `ENDEXCEPT` in yield mode, a synchronous call, or its end. Every
//! tick, before a task resumes, the VM runs its `until` handlers from the
//! outermost block inwards. A handler that reaches `ITEREXCEPT` lets the
//! next one run, and the task then resumes where it stopped. A handler that
//! reaches `BRKEXCEPT` removes its block and continues past it.

use std::{collections::HashSet, sync::Arc};

use super::{
    chl::{Chl, DataType, Instruction, Opcode, Script},
    natives::{NATIVES, VARIADIC},
};

/// Instructions one task may execute in a tick before the VM forces a yield.
const TICK_BUDGET: usize = 200_000;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Value {
    Int(i32),
    Float(f32),
    Bool(bool),
    Object(u32),
    /// One component of a vector. Vectors occupy three consecutive cells.
    Coord(f32),
}

impl Default for Value {
    fn default() -> Self {
        Self::Float(0.0)
    }
}

impl Value {
    pub fn float(self) -> f32 {
        match self {
            Self::Int(value) => value as f32,
            Self::Float(value) | Self::Coord(value) => value,
            Self::Bool(value) => value as u8 as f32,
            Self::Object(id) => id as f32,
        }
    }

    pub fn int(self) -> i32 {
        match self {
            Self::Int(value) => value,
            Self::Float(value) | Self::Coord(value) => value as i32,
            Self::Bool(value) => value as i32,
            Self::Object(id) => id as i32,
        }
    }

    pub fn truthy(self) -> bool {
        match self {
            Self::Bool(value) => value,
            Self::Object(id) => id != 0,
            other => other.float() != 0.0,
        }
    }

    /// The object id held by a value, if it can name one.
    pub fn object(self) -> u32 {
        match self {
            Self::Object(id) => id,
            Self::Int(id) if id > 0 => id as u32,
            Self::Float(id) if id >= 1.0 => id as u32,
            _ => 0,
        }
    }

    fn cast(self, kind: DataType) -> Self {
        match kind {
            DataType::Int => Self::Int(self.int()),
            DataType::Float => Self::Float(self.float()),
            DataType::Bool => Self::Bool(self.truthy()),
            DataType::Object => Self::Object(self.object()),
            DataType::Vector => Self::Coord(self.float()),
            _ => self,
        }
    }

    fn same(self, other: Self) -> bool {
        match (self, other) {
            (Self::Object(a), Self::Object(b)) => a == b,
            (Self::Object(a), other) | (other, Self::Object(a)) => a == other.object(),
            (a, b) => a.float() == b.float(),
        }
    }
}

pub type TaskId = u32;

/// Something a native function asks the VM to do once it returns.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Stop every task whose source file is listed, or every task whose file
    /// is not listed when `excluding` is set. The calling task is spared.
    StopFiles {
        files: Vec<String>,
        excluding: bool,
    },
    StopScript(String),
    Start(String),
}

/// What a native function can see of the VM while it runs.
pub struct NativeContext<'a> {
    pub program: &'a Chl,
    pub script: &'a Script,
    pub task: TaskId,
    pub time: f64,
    pub requests: &'a mut Vec<Request>,
}

impl NativeContext<'_> {
    pub fn string(&self, value: Value) -> String {
        self.program
            .string_at(value.int().max(0) as u32)
            .unwrap_or_default()
    }
}

/// The game side of the VM: implements native functions.
pub trait Host {
    /// Runs native function `index` (see [`NATIVES`]). `args` lists the
    /// popped cells in the order the script pushed them. The returned cells
    /// are pushed in order; missing results are filled with zeros.
    fn call(&mut self, context: &mut NativeContext<'_>, index: usize, args: &[Value])
    -> Vec<Value>;
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub script: usize,
    ip: u32,
    stack: Vec<Value>,
    locals: Vec<Value>,
    handlers: Vec<u32>,
    handler: Option<HandlerRun>,
    waiting_for: Option<TaskId>,
    parent: Option<TaskId>,
    sleep: Option<(u32, f64)>,
    stopped: bool,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
struct HandlerRun {
    resume: u32,
    index: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    StackUnderflow { script: String, ip: u32 },
    BadJump { script: String, ip: u32 },
    BadScript { script: String, id: u32 },
    BadNative { script: String, index: u32 },
    BadVariable { script: String, id: u32 },
}

pub struct Vm {
    program: Arc<Chl>,
    globals: Vec<Value>,
    tasks: Vec<Task>,
    next_id: TaskId,
    time: f64,
    pub faults: Vec<Fault>,
}

/// The running state of a [`Vm`], without its program, for saved games.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct VmState {
    globals: Vec<Value>,
    tasks: Vec<Task>,
    next_id: TaskId,
    time: f64,
    /// The script each task runs, by name, to tell a different program apart.
    scripts: Vec<String>,
}

enum Flow {
    Next,
    Jump(u32),
    Yield(u32),
    Wait(u32),
    Stop,
}

impl Vm {
    pub fn new(program: Arc<Chl>) -> Self {
        let globals = vec![Value::default(); program.globals.len() + 1];
        Self {
            program,
            globals,
            tasks: Vec::new(),
            next_id: 1,
            time: 0.0,
            faults: Vec::new(),
        }
    }

    /// The state to save, so [`Vm::restore`] can carry on from it.
    pub fn snapshot(&self) -> VmState {
        VmState {
            globals: self.globals.clone(),
            tasks: self.tasks.clone(),
            next_id: self.next_id,
            time: self.time,
            scripts: self
                .tasks
                .iter()
                .map(|task| self.program.scripts[task.script].name.clone())
                .collect(),
        }
    }

    /// Carries on from `state` with `program`, which has to be the program
    /// the state was taken from.
    pub fn restore(program: Arc<Chl>, state: VmState) -> Result<Self, String> {
        if state.globals.len() != program.globals.len() + 1 {
            return Err(format!(
                "the saved game has {} global variables, the scripts {}",
                state.globals.len().saturating_sub(1),
                program.globals.len()
            ));
        }
        if state.scripts.len() != state.tasks.len() {
            return Err("the saved game's tasks do not match their scripts".into());
        }
        for (task, name) in state.tasks.iter().zip(&state.scripts) {
            match program.scripts.get(task.script) {
                Some(script) if script.name == *name => {}
                _ => return Err(format!("the scripts have no {name} where it was saved")),
            }
            if task.ip as usize >= program.code.len() {
                return Err(format!("{name} was saved past the end of the scripts"));
            }
        }
        Ok(Self {
            program,
            globals: state.globals,
            tasks: state.tasks,
            next_id: state.next_id,
            time: state.time,
            faults: Vec::new(),
        })
    }

    pub fn program(&self) -> &Arc<Chl> {
        &self.program
    }

    pub fn time(&self) -> f64 {
        self.time
    }

    /// Starts every script the file marks as auto-start.
    pub fn start_auto_scripts(&mut self) {
        for id in self.program.auto_start.clone() {
            if let Some(index) = self.script_index(id) {
                self.spawn(index, Vec::new(), None);
            }
        }
    }

    pub fn start(&mut self, name: &str) -> Option<TaskId> {
        let index = self.program.scripts.iter().position(|s| s.name == name)?;
        Some(self.spawn(index, Vec::new(), None))
    }

    /// Starts the named script at its first synchronous call to `callee`,
    /// skipping what comes before. Used to begin the campaign at a later
    /// land.
    pub fn start_at_call(&mut self, name: &str, callee: &str) -> Option<TaskId> {
        let index = self.program.scripts.iter().position(|s| s.name == name)?;
        let callee = self.program.scripts.iter().find(|s| s.name == callee)?.id;
        let entry = self.program.scripts[index].entry as usize;
        let end = self
            .program
            .scripts
            .iter()
            .map(|s| s.entry as usize)
            .filter(|start| *start > entry)
            .min()
            .unwrap_or(self.program.code.len());
        let call = (entry..end).find(|&ip| {
            let instruction = self.program.code[ip];
            instruction.opcode == Opcode::Call && instruction.data == callee
        })?;
        let id = self.spawn(index, Vec::new(), None);
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) {
            task.ip = call as u32;
        }
        Some(id)
    }

    pub fn global(&self, name: &str) -> Option<Value> {
        let index = self.program.globals.iter().position(|g| g == name)?;
        self.globals.get(index + 1).copied()
    }

    pub fn set_global(&mut self, name: &str, value: Value) -> bool {
        match self.program.globals.iter().position(|g| g == name) {
            Some(index) => {
                self.globals[index + 1] = value;
                true
            }
            None => false,
        }
    }

    pub fn is_running(&self, name: &str) -> bool {
        self.tasks
            .iter()
            .any(|task| !task.stopped && self.program.scripts[task.script].name == name)
    }

    pub fn running_scripts(&self) -> impl Iterator<Item = &str> {
        self.tasks
            .iter()
            .filter(|task| !task.stopped)
            .map(|task| self.program.scripts[task.script].name.as_str())
    }

    /// The named script's task and every running task it started, directly
    /// or through other tasks, in breadth-first order.
    pub fn descendants(&self, root: &str) -> Vec<TaskId> {
        let mut found: Vec<TaskId> = self
            .tasks
            .iter()
            .filter(|task| !task.stopped && self.program.scripts[task.script].name == root)
            .map(|task| task.id)
            .collect();
        let mut next = 0;
        while next < found.len() {
            let id = found[next];
            next += 1;
            for task in &self.tasks {
                if !task.stopped && task.parent == Some(id) && !found.contains(&task.id) {
                    found.push(task.id);
                }
            }
        }
        found
    }

    /// The tasks from the named script down its chain of synchronous calls,
    /// outermost first. The last one is the task the chain is waiting on.
    pub fn wait_chain(&self, root: &str) -> Vec<TaskId> {
        let mut chain = Vec::new();
        let mut current = self
            .tasks
            .iter()
            .find(|task| !task.stopped && self.program.scripts[task.script].name == root);
        while let Some(task) = current {
            chain.push(task.id);
            current = task
                .waiting_for
                .and_then(|child| self.tasks.iter().find(|t| t.id == child && !t.stopped));
        }
        chain
    }

    pub fn script_of(&self, id: TaskId) -> Option<&str> {
        self.tasks
            .iter()
            .find(|task| task.id == id)
            .map(|task| self.program.scripts[task.script].name.as_str())
    }

    pub fn is_alive(&self, id: TaskId) -> bool {
        self.tasks.iter().any(|task| task.id == id && !task.stopped)
    }

    pub fn task_count(&self) -> usize {
        self.tasks.iter().filter(|task| !task.stopped).count()
    }

    /// The source line each task is at, for diagnostics.
    pub fn task_lines(&self) -> Vec<(String, u32)> {
        self.tasks
            .iter()
            .filter(|task| !task.stopped)
            .map(|task| {
                let line = self
                    .program
                    .code
                    .get(task.ip as usize)
                    .map_or(0, |instruction| instruction.line);
                (self.program.scripts[task.script].name.clone(), line)
            })
            .collect()
    }

    fn script_index(&self, id: u32) -> Option<usize> {
        let script = self.program.script_by_id(id)?;
        self.program
            .scripts
            .iter()
            .position(|candidate| std::ptr::eq(candidate, script))
    }

    fn spawn(&mut self, script: usize, arguments: Vec<Value>, parent: Option<TaskId>) -> TaskId {
        let id = self.next_id;
        self.next_id += 1;
        let definition = &self.program.scripts[script];
        self.tasks.push(Task {
            id,
            script,
            ip: definition.entry,
            stack: arguments,
            locals: vec![Value::default(); definition.locals.len()],
            handlers: Vec::new(),
            handler: None,
            waiting_for: None,
            parent,
            sleep: None,
            stopped: false,
        });
        id
    }

    /// Advances game time by `seconds` and runs every task for one tick.
    pub fn tick(&mut self, host: &mut dyn Host, seconds: f64) {
        self.time += seconds;
        let mut index = 0;
        while index < self.tasks.len() {
            let task = &self.tasks[index];
            let blocked = task.stopped
                || task
                    .waiting_for
                    .is_some_and(|child| self.tasks.iter().any(|t| t.id == child && !t.stopped));
            if !blocked {
                self.tasks[index].waiting_for = None;
                self.run_task(index, host);
            }
            index += 1;
        }
        // Tasks outlive the task that started them; they pass to its parent
        // so each still traces back to the script that began the chain.
        let ended: Vec<(TaskId, Option<TaskId>)> = self
            .tasks
            .iter()
            .filter(|task| task.stopped)
            .map(|task| (task.id, task.parent))
            .collect();
        if !ended.is_empty() {
            for task in self.tasks.iter_mut().filter(|task| !task.stopped) {
                while let Some((_, grandparent)) =
                    ended.iter().find(|(id, _)| Some(*id) == task.parent)
                {
                    task.parent = *grandparent;
                }
            }
        }
        self.tasks.retain(|task| !task.stopped);
    }

    fn run_task(&mut self, index: usize, host: &mut dyn Host) {
        {
            let task = &mut self.tasks[index];
            if task.handler.is_none() && !task.handlers.is_empty() {
                task.handler = Some(HandlerRun {
                    resume: task.ip,
                    index: 0,
                });
                task.ip = task.handlers[0];
            }
        }
        for _ in 0..TICK_BUDGET {
            let ip = self.tasks[index].ip;
            let Some(instruction) = self.program.code.get(ip as usize).copied() else {
                let script = self.script_name(index);
                self.faults.push(Fault::BadJump { script, ip });
                self.tasks[index].stopped = true;
                return;
            };
            match self.step(index, instruction, host) {
                Flow::Next => self.tasks[index].ip = ip + 1,
                Flow::Jump(target) => self.tasks[index].ip = target,
                Flow::Yield(target) => {
                    self.tasks[index].ip = target;
                    return;
                }
                Flow::Wait(target) => {
                    self.tasks[index].ip = target;
                    return;
                }
                Flow::Stop => {
                    self.stop_task(index);
                    return;
                }
            }
            if self.tasks[index].stopped {
                return;
            }
        }
    }

    fn script_name(&self, index: usize) -> String {
        self.program.scripts[self.tasks[index].script].name.clone()
    }

    fn stop_task(&mut self, index: usize) {
        let id = self.tasks[index].id;
        self.tasks[index].stopped = true;
        // Children started synchronously die with their caller.
        let children: Vec<usize> = (0..self.tasks.len())
            .filter(|&i| {
                self.tasks[i].parent == Some(id)
                    && !self.tasks[i].stopped
                    && self.tasks[index].waiting_for == Some(self.tasks[i].id)
            })
            .collect();
        for child in children {
            self.stop_task(child);
        }
    }

    fn pop(&mut self, index: usize, ip: u32) -> Value {
        match self.tasks[index].stack.pop() {
            Some(value) => value,
            None => {
                let script = self.script_name(index);
                self.faults.push(Fault::StackUnderflow { script, ip });
                Value::default()
            }
        }
    }

    fn push(&mut self, index: usize, value: Value) {
        self.tasks[index].stack.push(value);
    }

    fn variable(&mut self, index: usize, id: u32) -> Option<&mut Value> {
        let task = &self.tasks[index];
        let script = &self.program.scripts[task.script];
        if id > script.variables_offset {
            let local = (id - script.variables_offset - 1) as usize;
            self.tasks[index].locals.get_mut(local)
        } else {
            self.globals.get_mut(id as usize)
        }
    }

    fn load(&mut self, index: usize, id: u32) -> Value {
        match self.variable(index, id) {
            Some(value) => *value,
            None => {
                let script = self.script_name(index);
                self.faults.push(Fault::BadVariable { script, id });
                Value::default()
            }
        }
    }

    fn store(&mut self, index: usize, id: u32, value: Value) {
        match self.variable(index, id) {
            Some(slot) => *slot = value,
            None => {
                let script = self.script_name(index);
                self.faults.push(Fault::BadVariable { script, id });
            }
        }
    }

    fn jump(&self, instruction: Instruction) -> Flow {
        if instruction.mode == 1 {
            Flow::Jump(instruction.data)
        } else {
            Flow::Yield(instruction.data)
        }
    }

    fn step(&mut self, index: usize, instruction: Instruction, host: &mut dyn Host) -> Flow {
        let ip = self.tasks[index].ip;
        match instruction.opcode {
            Opcode::End => Flow::Stop,
            Opcode::Line => Flow::Next,
            Opcode::Push => {
                let value = if instruction.mode == 1 {
                    self.load(index, instruction.data)
                } else {
                    match instruction.kind {
                        DataType::Int => Value::Int(instruction.data as i32),
                        DataType::Bool => Value::Bool(instruction.data != 0),
                        DataType::Object => Value::Object(instruction.data),
                        DataType::Vector => Value::Coord(instruction.float()),
                        _ => Value::Float(instruction.float()),
                    }
                };
                self.push(index, value);
                Flow::Next
            }
            Opcode::Pop => {
                let value = self.pop(index, ip);
                if instruction.mode == 1 {
                    self.store(index, instruction.data, value);
                }
                Flow::Next
            }
            Opcode::Add | Opcode::Sub | Opcode::Mul | Opcode::Div | Opcode::Mod
                if instruction.kind == DataType::Vector =>
            {
                let mut right = [0.0; 3];
                let mut left = [0.0; 3];
                if matches!(instruction.opcode, Opcode::Add | Opcode::Sub) {
                    for slot in right.iter_mut().rev() {
                        *slot = self.pop(index, ip).float();
                    }
                } else {
                    right = [self.pop(index, ip).float(); 3];
                }
                for slot in left.iter_mut().rev() {
                    *slot = self.pop(index, ip).float();
                }
                for axis in 0..3 {
                    let value = match instruction.opcode {
                        Opcode::Add => left[axis] + right[axis],
                        Opcode::Sub => left[axis] - right[axis],
                        Opcode::Mul => left[axis] * right[axis],
                        Opcode::Div if right[axis] != 0.0 => left[axis] / right[axis],
                        _ => 0.0,
                    };
                    self.push(index, Value::Coord(value));
                }
                Flow::Next
            }
            Opcode::Add | Opcode::Sub | Opcode::Mul | Opcode::Div | Opcode::Mod => {
                let right = self.pop(index, ip);
                let left = self.pop(index, ip);
                let value = if instruction.kind == DataType::Int {
                    let (a, b) = (left.int(), right.int());
                    Value::Int(match instruction.opcode {
                        Opcode::Add => a.wrapping_add(b),
                        Opcode::Sub => a.wrapping_sub(b),
                        Opcode::Mul => a.wrapping_mul(b),
                        Opcode::Div if b != 0 => a / b,
                        Opcode::Mod if b != 0 => a % b,
                        _ => 0,
                    })
                } else {
                    let (a, b) = (left.float(), right.float());
                    Value::Float(match instruction.opcode {
                        Opcode::Add => a + b,
                        Opcode::Sub => a - b,
                        Opcode::Mul => a * b,
                        Opcode::Div if b != 0.0 => a / b,
                        Opcode::Mod if b != 0.0 => a - b * (a / b).trunc(),
                        _ => 0.0,
                    })
                };
                self.push(index, value);
                Flow::Next
            }
            Opcode::Neg => {
                let value = self.pop(index, ip);
                let value = match value {
                    Value::Int(value) => Value::Int(-value),
                    other => Value::Float(-other.float()),
                };
                self.push(index, value);
                Flow::Next
            }
            Opcode::Not => {
                let value = self.pop(index, ip).truthy();
                self.push(index, Value::Bool(!value));
                Flow::Next
            }
            Opcode::And | Opcode::Or => {
                let right = self.pop(index, ip).truthy();
                let left = self.pop(index, ip).truthy();
                let value = if instruction.opcode == Opcode::And {
                    left && right
                } else {
                    left || right
                };
                self.push(index, Value::Bool(value));
                Flow::Next
            }
            Opcode::Eq | Opcode::Neq if instruction.kind == DataType::Vector => {
                let mut cells = [0.0; 6];
                for slot in cells.iter_mut().rev() {
                    *slot = self.pop(index, ip).float();
                }
                let equal = cells[..3] == cells[3..];
                self.push(
                    index,
                    Value::Bool(equal == (instruction.opcode == Opcode::Eq)),
                );
                Flow::Next
            }
            Opcode::Eq | Opcode::Neq | Opcode::Geq | Opcode::Leq | Opcode::Gt | Opcode::Lt => {
                let right = self.pop(index, ip);
                let left = self.pop(index, ip);
                let (a, b) = (left.float(), right.float());
                let value = match instruction.opcode {
                    Opcode::Eq => left.same(right),
                    Opcode::Neq => !left.same(right),
                    Opcode::Geq => a >= b,
                    Opcode::Leq => a <= b,
                    Opcode::Gt => a > b,
                    _ => a < b,
                };
                self.push(index, Value::Bool(value));
                Flow::Next
            }
            Opcode::Jz => {
                if self.pop(index, ip).truthy() {
                    Flow::Next
                } else {
                    self.jump(instruction)
                }
            }
            Opcode::Jmp => self.jump(instruction),
            Opcode::Sleep => {
                let seconds = self.pop(index, ip).float() as f64;
                let now = self.time;
                let task = &mut self.tasks[index];
                let start = match task.sleep {
                    Some((at, start)) if at == ip => start,
                    _ => {
                        task.sleep = Some((ip, now));
                        now
                    }
                };
                let done = now - start >= seconds - 1e-6;
                if done {
                    task.sleep = None;
                }
                self.push(index, Value::Bool(done));
                Flow::Next
            }
            Opcode::Except => {
                self.tasks[index].handlers.push(instruction.data);
                Flow::Next
            }
            Opcode::EndExcept => {
                if instruction.mode == 1 {
                    Flow::Yield(ip + 1)
                } else {
                    let task = &mut self.tasks[index];
                    task.handlers.pop();
                    Flow::Next
                }
            }
            Opcode::IterExcept => {
                let task = &mut self.tasks[index];
                match task.handler {
                    Some(run) if run.index + 1 < task.handlers.len() => {
                        let next = run.index + 1;
                        task.handler = Some(HandlerRun {
                            resume: run.resume,
                            index: next,
                        });
                        Flow::Jump(task.handlers[next])
                    }
                    Some(run) => {
                        task.handler = None;
                        Flow::Jump(run.resume)
                    }
                    None => Flow::Next,
                }
            }
            Opcode::RetExcept => {
                let task = &mut self.tasks[index];
                match task.handler.take() {
                    Some(run) => Flow::Jump(run.resume),
                    None => Flow::Next,
                }
            }
            Opcode::BrkExcept => {
                let task = &mut self.tasks[index];
                if let Some(run) = task.handler.take() {
                    task.handlers.truncate(run.index);
                }
                task.sleep = None;
                task.stack.clear();
                Flow::Next
            }
            Opcode::Cast => {
                if instruction.mode == 1 {
                    self.store(index, instruction.data, Value::Float(0.0));
                } else {
                    let value = self.pop(index, ip).cast(instruction.kind);
                    self.push(index, value);
                }
                Flow::Next
            }
            Opcode::Swap => {
                let stack = &mut self.tasks[index].stack;
                let length = stack.len();
                if instruction.kind == DataType::Int || instruction.data == 0 {
                    if length >= 2 {
                        stack.swap(length - 1, length - 2);
                    }
                } else if length >= instruction.data as usize && length > 0 {
                    let depth = instruction.data as usize;
                    if instruction.mode == 0 {
                        let top = stack[length - 1];
                        stack.insert(length - depth, top);
                    } else {
                        let copy = stack[length - depth];
                        stack.push(copy);
                    }
                }
                Flow::Next
            }
            Opcode::Call => {
                let Some(script) = self.script_index(instruction.data) else {
                    let name = self.script_name(index);
                    self.faults.push(Fault::BadScript {
                        script: name,
                        id: instruction.data,
                    });
                    return Flow::Next;
                };
                let count = self.program.scripts[script].parameters as usize;
                let stack = &mut self.tasks[index].stack;
                let split = stack.len().saturating_sub(count);
                // The callee pops its parameters in declaration order, so
                // the first argument pushed must end on top of its stack.
                let mut arguments = stack.split_off(split);
                arguments.reverse();
                let parent = self.tasks[index].id;
                let child = self.spawn(script, arguments, Some(parent));
                if instruction.mode == 0 {
                    self.tasks[index].waiting_for = Some(child);
                    Flow::Wait(ip + 1)
                } else {
                    Flow::Next
                }
            }
            Opcode::Sys => self.native(index, instruction, host),
        }
    }

    fn native(&mut self, index: usize, instruction: Instruction, host: &mut dyn Host) -> Flow {
        let ip = self.tasks[index].ip;
        let number = instruction.data as usize;
        let Some(spec) = NATIVES.get(number) else {
            let script = self.script_name(index);
            self.faults.push(Fault::BadNative {
                script,
                index: instruction.data,
            });
            return Flow::Next;
        };
        let count = if spec.args == VARIADIC {
            // SNAPSHOT / UPDATE_SNAPSHOT end with: values..., count, challenge.
            let fixed = if spec.name == "SNAPSHOT" { 11 } else { 4 };
            let stack = &self.tasks[index].stack;
            let extra = stack
                .len()
                .checked_sub(2)
                .map_or(0, |at| stack[at].int().max(0) as usize);
            fixed + extra + 2
        } else {
            spec.args as usize
        };
        let mut arguments = vec![Value::default(); count];
        for slot in arguments.iter_mut().rev() {
            *slot = self.pop(index, ip);
        }
        let mut requests = Vec::new();
        let program = self.program.clone();
        let script = &program.scripts[self.tasks[index].script];
        let mut context = NativeContext {
            program: &program,
            script,
            task: self.tasks[index].id,
            time: self.time,
            requests: &mut requests,
        };
        let mut results = host.call(&mut context, number, &arguments);
        results.resize(spec.results as usize, Value::default());
        for value in results {
            self.push(index, value);
        }
        let caller = self.tasks[index].id;
        for request in requests {
            self.apply(request, caller);
        }
        if self.tasks[index].stopped {
            Flow::Stop
        } else {
            Flow::Next
        }
    }

    fn apply(&mut self, request: Request, caller: TaskId) {
        match request {
            Request::StopFiles { files, excluding } => {
                let files: HashSet<String> = files.iter().map(|f| f.to_ascii_lowercase()).collect();
                let protected = self.ancestry(caller);
                for i in 0..self.tasks.len() {
                    let file = self.program.scripts[self.tasks[i].script]
                        .file
                        .to_ascii_lowercase();
                    let listed = files.contains(&file);
                    if listed != excluding && !protected.contains(&self.tasks[i].id) {
                        self.tasks[i].stopped = true;
                    }
                }
            }
            Request::StopScript(name) => {
                for i in 0..self.tasks.len() {
                    if self.program.scripts[self.tasks[i].script]
                        .name
                        .eq_ignore_ascii_case(&name)
                    {
                        self.stop_task(i);
                    }
                }
            }
            Request::Start(name) => {
                self.start(&name);
            }
        }
    }

    /// The caller and every task waiting on it, directly or indirectly.
    fn ancestry(&self, id: TaskId) -> HashSet<TaskId> {
        let mut set = HashSet::from([id]);
        let mut current = id;
        while let Some(parent) = self
            .tasks
            .iter()
            .find(|task| task.waiting_for == Some(current) && !task.stopped)
        {
            if !set.insert(parent.id) {
                break;
            }
            current = parent.id;
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lhvm::chl::tests::Builder;

    #[derive(Default)]
    struct Recorder {
        calls: Vec<(usize, Vec<Value>)>,
        answer: Vec<Value>,
    }

    impl Host for Recorder {
        fn call(&mut self, _: &mut NativeContext<'_>, index: usize, args: &[Value]) -> Vec<Value> {
            self.calls.push((index, args.to_vec()));
            self.answer.clone()
        }
    }

    const PUSH: u32 = 2;
    const POP: u32 = 3;
    const SYS: u32 = 5;
    const JZ: u32 = 1;
    const JMP: u32 = 20;
    const SLEEP: u32 = 21;
    const EXCEPT: u32 = 22;
    const CALL: u32 = 24;
    const ENDEXCEPT: u32 = 25;
    const ITEREXCEPT: u32 = 27;
    const BRKEXCEPT: u32 = 28;
    const SWAP: u32 = 29;
    const END: u32 = 0;
    const FLOAT: u32 = 2;
    const INT: u32 = 1;

    fn f(value: f32) -> u32 {
        value.to_bits()
    }

    fn vm(
        code: Vec<[u32; 5]>,
        scripts: Vec<(&'static str, &'static str, Vec<&'static str>, u32, u32)>,
    ) -> Vm {
        let bytes = Builder {
            globals: vec!["G"],
            code,
            scripts,
            auto_start: vec![1],
            data: b"main.txt\0".to_vec(),
        }
        .build();
        let mut vm = Vm::new(Arc::new(Chl::parse(&bytes).unwrap()));
        vm.start_auto_scripts();
        vm
    }

    #[test]
    fn calls_natives_with_arguments_in_push_order() {
        let create = NATIVES.iter().position(|n| n.name == "CREATE").unwrap() as u32;
        let mut vm = vm(
            vec![
                [PUSH, 0, INT, 3, 0],
                [PUSH, 0, INT, 7, 0],
                [PUSH, 0, FLOAT, f(1.0), 0],
                [PUSH, 0, FLOAT, f(2.0), 0],
                [PUSH, 0, FLOAT, f(3.0), 0],
                [SYS, 0, 0, create, 0],
                [POP, 1, FLOAT, 1, 0],
                [END, 0, 0, 0, 0],
            ],
            vec![("Main", "main.txt", vec![], 0, 0)],
        );
        let mut host = Recorder {
            answer: vec![Value::Object(42)],
            ..Default::default()
        };
        vm.tick(&mut host, 0.1);
        assert_eq!(host.calls[0].0, create as usize);
        assert_eq!(
            host.calls[0].1,
            [
                Value::Int(3),
                Value::Int(7),
                Value::Float(1.0),
                Value::Float(2.0),
                Value::Float(3.0)
            ]
        );
        assert_eq!(vm.global("G"), Some(Value::Object(42)));
        assert_eq!(vm.task_count(), 0);
    }

    #[test]
    fn sleep_waits_for_game_time() {
        // wait 1 second; G = 1
        let mut vm = vm(
            vec![
                [PUSH, 0, FLOAT, f(1.0), 0],
                [SLEEP, 0, FLOAT, 0, 0],
                [JZ, 0, INT, 0, 0],
                [PUSH, 0, FLOAT, f(1.0), 0],
                [POP, 1, FLOAT, 1, 0],
                [END, 0, 0, 0, 0],
            ],
            vec![("Main", "main.txt", vec![], 0, 0)],
        );
        let mut host = Recorder::default();
        for _ in 0..9 {
            vm.tick(&mut host, 0.1);
        }
        assert_eq!(vm.global("G"), Some(Value::Float(0.0)));
        vm.tick(&mut host, 0.1);
        vm.tick(&mut host, 0.1);
        assert_eq!(vm.global("G"), Some(Value::Float(1.0)));
    }

    #[test]
    fn until_handler_breaks_an_endless_loop() {
        // begin loop (G = G + 1) until G >= 3 end loop; G = 100
        let mut vm = vm(
            vec![
                /* 0 */ [EXCEPT, 0, INT, 7, 0],
                /* 1 */ [PUSH, 1, FLOAT, 1, 0],
                /* 2 */ [PUSH, 0, FLOAT, f(1.0), 0],
                /* 3 */ [4, 0, FLOAT, 0, 0],
                /* 4 */ [POP, 1, FLOAT, 1, 0],
                /* 5 */ [JMP, 0, INT, 1, 0],
                /* 6 */ [END, 0, 0, 0, 0],
                /* 7 */ [PUSH, 1, FLOAT, 1, 0],
                /* 8 */ [PUSH, 0, FLOAT, f(3.0), 0],
                /* 9 */ [16, 0, FLOAT, 0, 0],
                /* 10 */ [JZ, 1, INT, 13, 0],
                /* 11 */ [BRKEXCEPT, 0, INT, 0, 0],
                /* 12 */ [JMP, 1, INT, 14, 0],
                /* 13 */ [ITEREXCEPT, 0, INT, 0, 0],
                /* 14 */ [PUSH, 0, FLOAT, f(100.0), 0],
                /* 15 */ [POP, 1, FLOAT, 1, 0],
                /* 16 */ [END, 0, 0, 0, 0],
            ],
            vec![("Main", "main.txt", vec![], 0, 0)],
        );
        let mut host = Recorder::default();
        for _ in 0..3 {
            vm.tick(&mut host, 0.1);
        }
        assert_eq!(vm.global("G"), Some(Value::Float(3.0)));
        vm.tick(&mut host, 0.1);
        assert_eq!(vm.global("G"), Some(Value::Float(100.0)));
        assert_eq!(vm.task_count(), 0);
    }

    #[test]
    fn synchronous_calls_wait_and_pass_parameters() {
        let mut vm = vm(
            vec![
                // Main: run script Child(5); G = G * 2
                /* 0 */
                [PUSH, 0, FLOAT, f(5.0), 0],
                /* 1 */ [CALL, 0, INT, 2, 0],
                /* 2 */ [PUSH, 1, FLOAT, 1, 0],
                /* 3 */ [PUSH, 0, FLOAT, f(2.0), 0],
                /* 4 */ [8, 0, FLOAT, 0, 0],
                /* 5 */ [POP, 1, FLOAT, 1, 0],
                /* 6 */ [END, 0, 0, 0, 0],
                // Child(Value): yield; G = Value
                /* 7 */
                [POP, 1, FLOAT, 2, 0],
                /* 8 */ [ENDEXCEPT, 1, INT, 0, 0],
                /* 9 */ [PUSH, 1, FLOAT, 2, 0],
                /* 10 */ [POP, 1, FLOAT, 1, 0],
                /* 11 */ [END, 0, 0, 0, 0],
            ],
            vec![
                ("Main", "main.txt", vec![], 0, 0),
                ("Child", "main.txt", vec!["Value"], 7, 1),
            ],
        );
        let mut host = Recorder::default();
        vm.tick(&mut host, 0.1);
        assert_eq!(vm.global("G"), Some(Value::Float(0.0)));
        vm.tick(&mut host, 0.1);
        assert_eq!(vm.global("G"), Some(Value::Float(5.0)));
        vm.tick(&mut host, 0.1);
        assert_eq!(vm.global("G"), Some(Value::Float(10.0)));
    }

    #[test]
    fn parameters_arrive_in_declaration_order() {
        let mut vm = vm(
            vec![
                // Main: run script Child(1, 2)
                /* 0 */
                [PUSH, 0, FLOAT, f(1.0), 0],
                /* 1 */ [PUSH, 0, FLOAT, f(2.0), 0],
                /* 2 */ [CALL, 0, INT, 2, 0],
                /* 3 */ [END, 0, 0, 0, 0],
                // Child(First, Second): G = First - Second
                /* 4 */
                [POP, 1, FLOAT, 2, 0],
                /* 5 */ [POP, 1, FLOAT, 3, 0],
                /* 6 */ [PUSH, 1, FLOAT, 2, 0],
                /* 7 */ [PUSH, 1, FLOAT, 3, 0],
                /* 8 */ [6, 0, FLOAT, 0, 0],
                /* 9 */ [POP, 1, FLOAT, 1, 0],
                /* 10 */ [END, 0, 0, 0, 0],
            ],
            vec![
                ("Main", "main.txt", vec![], 0, 0),
                ("Child", "main.txt", vec!["First", "Second"], 4, 2),
            ],
        );
        let mut host = Recorder::default();
        vm.tick(&mut host, 0.1);
        assert_eq!(vm.global("G"), Some(Value::Float(-1.0)));
    }

    #[test]
    fn starts_a_script_at_a_later_call() {
        let bytes = Builder {
            globals: vec!["G"],
            code: vec![
                // Main: run script First; run script Second
                /* 0 */
                [CALL, 0, INT, 2, 0],
                /* 1 */ [CALL, 0, INT, 3, 0],
                /* 2 */ [END, 0, 0, 0, 0],
                // First: G = 1
                /* 3 */
                [PUSH, 0, FLOAT, f(1.0), 0],
                /* 4 */ [POP, 1, FLOAT, 1, 0],
                /* 5 */ [END, 0, 0, 0, 0],
                // Second: G = G + 2
                /* 6 */
                [PUSH, 1, FLOAT, 1, 0],
                /* 7 */ [PUSH, 0, FLOAT, f(2.0), 0],
                /* 8 */ [4, 0, FLOAT, 0, 0],
                /* 9 */ [POP, 1, FLOAT, 1, 0],
                /* 10 */ [END, 0, 0, 0, 0],
            ],
            scripts: vec![
                ("Main", "main.txt", vec![], 0, 0),
                ("First", "main.txt", vec![], 3, 0),
                ("Second", "main.txt", vec![], 6, 0),
            ],
            auto_start: vec![],
            data: b"main.txt\0".to_vec(),
        }
        .build();
        let mut vm = Vm::new(Arc::new(Chl::parse(&bytes).unwrap()));
        let mut host = Recorder::default();
        assert!(vm.start_at_call("Main", "Second").is_some());
        for _ in 0..3 {
            vm.tick(&mut host, 0.1);
        }
        assert_eq!(vm.global("G"), Some(Value::Float(2.0)));
    }

    #[test]
    fn swap_copies_the_top_below_other_cells() {
        let mut vm = vm(
            vec![
                [PUSH, 0, FLOAT, f(1.0), 0],
                [PUSH, 0, FLOAT, f(2.0), 0],
                [PUSH, 0, FLOAT, f(3.0), 0],
                [SWAP, 0, FLOAT, 2, 0],
                [END, 0, 0, 0, 0],
            ],
            vec![("Main", "main.txt", vec![], 0, 0)],
        );
        let task = &mut vm.tasks[0];
        task.stack.clear();
        let mut host = Recorder::default();
        // Run without letting END clear the task so the stack can be read.
        for _ in 0..4 {
            let instruction = vm.program.code[vm.tasks[0].ip as usize];
            match vm.step(0, instruction, &mut host) {
                Flow::Next => vm.tasks[0].ip += 1,
                _ => unreachable!(),
            }
        }
        assert_eq!(
            vm.tasks[0].stack,
            [
                Value::Float(1.0),
                Value::Float(3.0),
                Value::Float(2.0),
                Value::Float(3.0)
            ]
        );
    }
}
