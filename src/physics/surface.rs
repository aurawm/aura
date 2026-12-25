//! The bicubic Bézier patch that turns a body's 4x4 nodes into a smooth sheet.
//!
//! Evenly spaced nodes reproduce a rectangle exactly, so a body at rest maps
//! one to one onto the screen. The sheet also always stays inside the convex
//! hull of its nodes, which is what lets collisions be tested on nodes alone.

use crate::geom::{Rect, Vec2, vec2};

/// Nodes along one side.
pub const SIDE: usize = 4;
pub const NODES: usize = SIDE * SIDE;

pub type Nodes = [Vec2; NODES];

/// Position of node `i` in the undeformed sheet, as (0..=1, 0..=1).
pub fn rest_uv(i: usize) -> Vec2 {
    let last = (SIDE - 1) as f64;
    vec2((i % SIDE) as f64 / last, (i / SIDE) as f64 / last)
}

/// Nodes of an undeformed sheet covering `rect`.
pub fn flat(rect: Rect) -> Nodes {
    std::array::from_fn(|i| rect.at(rest_uv(i)))
}

fn bernstein(t: f64) -> [f64; SIDE] {
    let s = 1.0 - t;
    [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t]
}

fn bernstein_slope(t: f64) -> [f64; SIDE] {
    let s = 1.0 - t;
    [
        -3.0 * s * s,
        3.0 * s * s - 6.0 * s * t,
        6.0 * s * t - 3.0 * t * t,
        3.0 * t * t,
    ]
}

/// How much each node contributes to the sheet at `uv`. Sums to 1.
pub fn weights(uv: Vec2) -> [f64; NODES] {
    let (bu, bv) = (bernstein(uv.x), bernstein(uv.y));
    std::array::from_fn(|i| bu[i % SIDE] * bv[i / SIDE])
}

pub fn blend(nodes: &Nodes, weights: &[f64; NODES]) -> Vec2 {
    let mut point = Vec2::ZERO;
    for (node, weight) in nodes.iter().zip(weights) {
        point += *node * *weight;
    }
    point
}

/// Point on the sheet at `uv`. Outside of 0..=1 the sheet continues along its
/// edge tangent, which keeps shadows and antialiased borders attached to a
/// deformed window without the cubic running away.
pub fn eval(nodes: &Nodes, uv: Vec2) -> Vec2 {
    let inside = vec2(uv.x.clamp(0.0, 1.0), uv.y.clamp(0.0, 1.0));
    let over = uv - inside;
    let (bu, bv) = (bernstein(inside.x), bernstein(inside.y));
    let (du, dv) = (bernstein_slope(inside.x), bernstein_slope(inside.y));

    let mut point = Vec2::ZERO;
    for (i, node) in nodes.iter().enumerate() {
        let (c, r) = (i % SIDE, i / SIDE);
        point += *node * (bu[c] * bv[r] + over.x * du[c] * bv[r] + over.y * bu[c] * dv[r]);
    }
    point
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECT: Rect = Rect::new(120.0, -40.0, 800.0, 450.0);

    #[test]
    fn a_flat_sheet_is_the_identity_even_past_its_edges() {
        let nodes = flat(RECT);
        for uv in [
            vec2(0.0, 0.0),
            vec2(1.0, 1.0),
            vec2(0.31, 0.77),
            vec2(-0.1, 0.5),
            vec2(1.2, -0.3),
        ] {
            let error = (eval(&nodes, uv) - RECT.at(uv)).length();
            assert!(error < 1e-9, "{uv:?} is off by {error}");
        }
    }

    #[test]
    fn weights_agree_with_eval_and_sum_to_one() {
        let mut nodes = flat(RECT);
        nodes[5] += vec2(37.0, -12.0);
        nodes[15] += vec2(-9.0, 60.0);
        for uv in [vec2(0.0, 1.0), vec2(0.5, 0.5), vec2(0.9, 0.2)] {
            let w = weights(uv);
            assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-12);
            assert!((blend(&nodes, &w) - eval(&nodes, uv)).length() < 1e-9);
        }
    }
}
