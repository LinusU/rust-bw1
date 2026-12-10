use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    sync::Arc,
};

use bevy::prelude::*;

use crate::legacy::{Block, CELL_SIDE, CELLS, Landscape};

const STEP: f32 = 5.0;
const PATCH: f32 = CELL_SIDE * CELLS as f32;
const MAX_SLOPE: f32 = 0.72;
const ENDPOINT_SEARCH: f32 = 24.0;
const MAX_EXPANSIONS: usize = 8192;
const CLEARANCE: f32 = 0.65;

const DIRECTIONS: [IVec2; 8] = [
    IVec2::NEG_X,
    IVec2::X,
    IVec2::NEG_Y,
    IVec2::Y,
    IVec2::new(-1, -1),
    IVec2::new(1, 1),
    IVec2::new(-1, 1),
    IVec2::new(1, -1),
];

pub(crate) struct Obstacle {
    pub(crate) min: Vec2,
    pub(crate) max: Vec2,
}

struct Node {
    height: f32,
    links: u8,
    region: u32,
    wet: bool,
}

#[derive(Resource)]
pub(crate) struct Navigation {
    landscape: Arc<Landscape>,
    origin: Vec2,
    dimensions: IVec2,
    nodes: Vec<Node>,
}

impl Navigation {
    pub(crate) fn build(landscape: Arc<Landscape>, obstacles: &[Obstacle]) -> Self {
        let mut min = Vec2::splat(f32::INFINITY);
        let mut max = Vec2::splat(f32::NEG_INFINITY);
        for block in &landscape.blocks {
            let corner = block_corner(block);
            min = min.min(corner);
            max = max.max(corner + Vec2::splat(PATCH));
        }
        let dimensions = ((max - min) / STEP).round().as_ivec2();
        let limit = (32.0 * PATCH / STEP) as i32;
        if dimensions.min_element() <= 0 || dimensions.max_element() > limit {
            return Self {
                landscape,
                origin: Vec2::ZERO,
                dimensions: IVec2::ZERO,
                nodes: Vec::new(),
            };
        }
        let mut navigation = Self {
            landscape,
            origin: min,
            dimensions,
            nodes: (0..dimensions.x as usize * dimensions.y as usize)
                .map(|_| Node {
                    height: f32::NAN,
                    links: 0,
                    region: 0,
                    wet: true,
                })
                .collect(),
        };
        let patch_steps = (PATCH / STEP) as i32;
        for block in &navigation.landscape.blocks {
            let corner = navigation.grid_coordinate(block_corner(block));
            for z in 0..patch_steps {
                for x in 0..patch_steps {
                    let Some(index) = navigation.index(corner + IVec2::new(x, z)) else {
                        continue;
                    };
                    let offset = (Vec2::new(x as f32, z as f32) + 0.5) * STEP;
                    let within = Vec2::new(offset.x, PATCH - offset.y) / CELL_SIDE;
                    let (height, wet) = ground_sample(&navigation.landscape, block, within);
                    navigation.nodes[index].wet = wet;
                    if let Some(height) = height {
                        navigation.nodes[index].height = height;
                        navigation.nodes[index].links = u8::MAX;
                    }
                }
            }
        }
        for obstacle in obstacles {
            navigation.clip_obstacle(obstacle);
        }
        navigation.link_terrain();
        navigation.label_regions();
        navigation
    }

    pub(crate) fn height(&self, xz: Vec2) -> Option<f32> {
        self.landscape.height_at(xz.x, -xz.y)
    }

    pub(crate) fn nearest_walkable(&self, target: Vec2, search_radius: f32) -> Option<Vec2> {
        self.nearest_node(target, search_radius)
            .map(|node| self.position(node))
    }

    pub(crate) fn shore_near(&self, xz: Vec2, radius: f32) -> Option<Vec2> {
        self.nearest_node_where(xz, radius, |node| {
            let grid = self.coordinate(node);
            self.nodes[node].links != 0
                && DIRECTIONS.iter().any(|&direction| {
                    self.index(grid + direction)
                        .is_none_or(|next| self.nodes[next].wet)
                })
        })
        .map(|node| self.position(node))
    }

    pub(crate) fn path(&self, start: Vec2, goal: Vec2) -> Option<Vec<Vec2>> {
        let origin = self.nearest_node(start, ENDPOINT_SEARCH)?;
        let destination = self.nearest_node(goal, ENDPOINT_SEARCH)?;
        if self.nodes[origin].region != self.nodes[destination].region {
            return None;
        }

        let target = self.coordinate(destination);
        let mut queue = BinaryHeap::new();
        let mut reached = HashMap::new();
        reached.insert(origin, (0, origin));
        queue.push(Reverse((
            distance_cost(self.coordinate(origin), target),
            0,
            origin,
        )));
        let mut expanded = 0;
        while let Some(Reverse((_, cost, node))) = queue.pop() {
            if node == destination {
                let mut path = vec![self.position(destination)];
                let mut current = destination;
                while current != origin {
                    current = reached[&current].1;
                    path.push(self.position(current));
                }
                path.reverse();
                if path[0].distance_squared(start) < 0.25f32.powi(2) {
                    path.remove(0);
                }
                return Some(path);
            }
            if cost != reached[&node].0 {
                continue;
            }
            if expanded == MAX_EXPANSIONS {
                break;
            }
            expanded += 1;
            let grid = self.coordinate(node);
            for (direction, next) in self.neighbors(node) {
                let climb = (self.nodes[next].height - self.nodes[node].height).abs();
                let step_cost = if direction < 4 { 10 } else { 14 };
                let next_cost = cost + step_cost + (climb * 1.5) as u32;
                if reached
                    .get(&next)
                    .is_some_and(|&(known, _)| next_cost >= known)
                {
                    continue;
                }
                reached.insert(next, (next_cost, node));
                let estimate = distance_cost(grid + DIRECTIONS[direction], target);
                queue.push(Reverse((next_cost + estimate, next_cost, next)));
            }
        }
        None
    }

    fn clip_obstacle(&mut self, obstacle: &Obstacle) {
        if !(obstacle.min.is_finite() && obstacle.max.is_finite()) {
            return;
        }
        let min = obstacle.min.min(obstacle.max) - Vec2::splat(CLEARANCE);
        let max = obstacle.min.max(obstacle.max) + Vec2::splat(CLEARANCE);
        let (lo, hi) = self.range(min - Vec2::splat(STEP), max + Vec2::splat(STEP));
        for z in lo.y..=hi.y {
            for x in lo.x..=hi.x {
                let Some(index) = self.index(IVec2::new(x, z)) else {
                    continue;
                };
                if !self.nodes[index].height.is_finite() {
                    continue;
                }
                let start = self.position(index);
                if start.cmpge(min).all() && start.cmple(max).all() {
                    self.nodes[index].height = f32::NAN;
                    self.nodes[index].links = 0;
                    continue;
                }
                for (i, direction) in DIRECTIONS.iter().enumerate() {
                    if crosses_box(start, direction.as_vec2() * STEP, min, max) {
                        self.nodes[index].links &= !(1 << i);
                        if let Some(other) = self.index(IVec2::new(x, z) + direction) {
                            self.nodes[other].links &= !(1 << (i ^ 1));
                        }
                    }
                }
            }
        }
    }

    fn link_terrain(&mut self) {
        for index in 0..self.nodes.len() {
            let links = self.nodes[index].links;
            let grid = self.coordinate(index);
            let height = self.nodes[index].height;
            let available = |at| {
                self.index(at)
                    .is_some_and(|i| self.nodes[i].height.is_finite())
            };
            let mut retained = 0;
            for (i, direction) in DIRECTIONS.into_iter().enumerate() {
                if links & (1 << i) == 0 {
                    continue;
                }
                let Some(other) = self.index(grid + direction) else {
                    continue;
                };
                if i >= 4
                    && (!available(grid + IVec2::new(direction.x, 0))
                        || !available(grid + IVec2::new(0, direction.y)))
                {
                    continue;
                }
                let step = direction.as_vec2().length() * STEP;
                if (self.nodes[other].height - height).abs() <= step * MAX_SLOPE {
                    retained |= 1 << i;
                }
            }
            self.nodes[index].links = retained;
        }
    }

    fn label_regions(&mut self) {
        let mut frontier = Vec::new();
        let mut region = 0;
        for index in 0..self.nodes.len() {
            if !self.nodes[index].height.is_finite() || self.nodes[index].region != 0 {
                continue;
            }
            region += 1;
            self.nodes[index].region = region;
            frontier.push(index);
            while let Some(current) = frontier.pop() {
                let grid = self.coordinate(current);
                let links = self.nodes[current].links;
                for (i, direction) in DIRECTIONS.into_iter().enumerate() {
                    if links & (1 << i) == 0 {
                        continue;
                    }
                    let next = self
                        .index(grid + direction)
                        .expect("navigation link stays in bounds");
                    if self.nodes[next].region == 0 {
                        self.nodes[next].region = region;
                        frontier.push(next);
                    }
                }
            }
        }
    }

    fn nearest_node(&self, target: Vec2, search_radius: f32) -> Option<usize> {
        self.nearest_node_where(target, search_radius, |_| true)
    }

    fn nearest_node_where(
        &self,
        target: Vec2,
        search_radius: f32,
        accept: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        if !target.is_finite() || !(search_radius >= 0.0 && search_radius.is_finite()) {
            return None;
        }
        let span = Vec2::splat(search_radius);
        let (lo, hi) = self.range(target - span, target + span);
        let mut nearest = None;
        let mut best = search_radius * search_radius;
        for z in lo.y..=hi.y {
            for x in lo.x..=hi.x {
                let Some(index) = self.index(IVec2::new(x, z)) else {
                    continue;
                };
                let distance = self.position(index).distance_squared(target);
                if self.nodes[index].region != 0 && distance <= best && accept(index) {
                    nearest = Some(index);
                    best = distance;
                }
            }
        }
        nearest
    }

    fn grid_coordinate(&self, position: Vec2) -> IVec2 {
        ((position - self.origin) / STEP).floor().as_ivec2()
    }

    fn range(&self, min: Vec2, max: Vec2) -> (IVec2, IVec2) {
        (
            self.grid_coordinate(min).max(IVec2::ZERO),
            self.grid_coordinate(max).min(self.dimensions - IVec2::ONE),
        )
    }

    fn coordinate(&self, index: usize) -> IVec2 {
        let width = self.dimensions.x as usize;
        IVec2::new((index % width) as i32, (index / width) as i32)
    }

    fn position(&self, index: usize) -> Vec2 {
        self.origin + (self.coordinate(index).as_vec2() + 0.5) * STEP
    }

    fn index(&self, coordinate: IVec2) -> Option<usize> {
        (coordinate.cmpge(IVec2::ZERO).all() && coordinate.cmplt(self.dimensions).all())
            .then(|| (coordinate.y * self.dimensions.x + coordinate.x) as usize)
    }

    fn neighbors(&self, index: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        let grid = self.coordinate(index);
        DIRECTIONS
            .into_iter()
            .enumerate()
            .filter_map(move |(i, direction)| {
                (self.nodes[index].links & (1 << i) != 0).then(|| {
                    (
                        i,
                        self.index(grid + direction)
                            .expect("navigation link stays in bounds"),
                    )
                })
            })
    }
}

fn block_corner(block: &Block) -> Vec2 {
    Vec2::new(block.origin[0], -block.origin[1] - PATCH)
}

fn ground_sample(landscape: &Landscape, block: &Block, within: Vec2) -> (Option<f32>, bool) {
    let x = within.x as usize;
    let z = within.y as usize;
    let local = within.fract();
    let corners = [(x, z), (x + 1, z), (x, z + 1), (x + 1, z + 1)];
    let cells = corners.map(|(x, z)| landscape.cell(block, x, z));
    let weights = cells[0].triangle_weights(local.x, local.y);
    let wet: f32 = corners
        .into_iter()
        .zip(weights)
        .map(|((x, z), weight)| landscape.water_at(block, x, z) * weight)
        .sum();
    if wet > 0.125 {
        return (None, true);
    }
    let [a, b, c, d] = cells.map(|cell| cell.height());
    let (dx, dz) = if cells[0].split() {
        if local.x + local.y <= 1.0 {
            (b - a, c - a)
        } else {
            (d - c, d - b)
        }
    } else if local.x >= local.y {
        (b - a, d - b)
    } else {
        (d - c, c - a)
    };
    let height = (dx.hypot(dz) <= CELL_SIDE * MAX_SLOPE).then(|| {
        [a, b, c, d]
            .into_iter()
            .zip(weights)
            .map(|(height, weight)| height * weight)
            .sum()
    });
    (height, false)
}

fn distance_cost(a: IVec2, b: IVec2) -> u32 {
    let offset = (a - b).abs();
    (10 * offset.max_element() + 4 * offset.min_element()) as u32
}

fn crosses_box(start: Vec2, delta: Vec2, min: Vec2, max: Vec2) -> bool {
    let mut entry = 0.0_f32;
    let mut exit = 1.0_f32;
    for axis in 0..2 {
        if delta[axis] == 0.0 {
            if start[axis] < min[axis] || start[axis] > max[axis] {
                return false;
            }
            continue;
        }
        let a = (min[axis] - start[axis]) / delta[axis];
        let b = (max[axis] - start[axis]) / delta[axis];
        entry = entry.max(a.min(b));
        exit = exit.min(a.max(b));
    }
    entry <= exit
}
