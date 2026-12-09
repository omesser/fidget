//! Where Character Instances land when they are brought to a display or off a
//! fullscreen one.

use super::{Point, SpriteFootprint, EDGE_CLEARANCE};
use crate::overlay::{display_index_for, stands_on};
use crate::visibility::Desktop;
use crate::window_source::Rect;

/// Where each sprite should stand to be on the display under `cursor`.
/// `floors` are the usable frames at the same indexes as `monitors`, so the
/// feet do not land behind the Dock.
pub fn bring_landings(
    sprites: &[SpriteFootprint],
    monitors: &[Rect],
    floors: &[Rect],
    cursor: Point,
) -> Option<Vec<Option<Point>>> {
    let on = display_index_for((cursor.x, cursor.y), monitors)?;
    let monitor = monitors[on];
    let floor = floors.get(on).copied().unwrap_or(monitor);
    let mut landings = vec![None; sprites.len()];

    let mut arrivals: Vec<usize> = sprites
        .iter()
        .enumerate()
        .filter(|(_, sprite)| !stands_on((sprite.feet.x, sprite.feet.y), &monitor))
        .map(|(index, _)| index)
        .collect();
    if arrivals.is_empty() {
        return Some(landings);
    }
    arrivals.sort_by(|&a, &b| {
        sprites[a]
            .feet
            .x
            .total_cmp(&sprites[b].feet.x)
            .then(a.cmp(&b))
    });

    let (left, right) = foot_bounds(&floor);
    let spans: Vec<f64> = arrivals
        .iter()
        .map(|&index| sprite_span(sprites[index].width))
        .collect();
    // Centre the row on the cursor, then shift it until it sits inside the
    // inset. A row wider than the display piles up at the far inset.
    let between: f64 = spans.windows(2).map(|pair| (pair[0] + pair[1]) / 2.0).sum();
    let mut start = cursor.x - between / 2.0;
    let end = start + between;
    if end > right {
        start -= end - right;
    }
    if start < left {
        start = left;
    }
    let mut xs = Vec::with_capacity(arrivals.len());
    let mut x = start;
    for (slot, span) in spans.iter().enumerate() {
        xs.push(x.clamp(left, right));
        if slot + 1 < spans.len() {
            x += (span + spans[slot + 1]) / 2.0;
        }
    }
    let stayers: Vec<(f64, f64)> = sprites
        .iter()
        .filter(|sprite| stands_on((sprite.feet.x, sprite.feet.y), &monitor))
        .map(|sprite| (sprite.feet.x, sprite_span(sprite.width)))
        .collect();
    // A right-click lands on whoever is already here. Slide the arrivals off
    // them; if the display cannot hold that, keep the overlap.
    if let Some(shift) = shift_off_stayers(&xs, &spans, &stayers, left, right) {
        for place in &mut xs {
            *place += shift;
        }
    }
    let y = floor.bottom();
    for (slot, &index) in arrivals.iter().enumerate() {
        landings[index] = Some(Point { x: xs[slot], y });
    }
    Some(landings)
}

/// Where each sprite on a fullscreen display teleports to the first free
/// display. `desktop.fullscreen` shares `monitors`' indexes. The rest stay
/// put, so a moved sprite plans nothing next time. No free display, no move.
pub fn bring_off_fullscreen(
    sprites: &[SpriteFootprint],
    monitors: &[Rect],
    floors: &[Rect],
    desktop: &Desktop,
) -> Vec<Option<Point>> {
    let mut landings = vec![None; sprites.len()];
    let Some(target) = desktop
        .first_free_display()
        .and_then(|index| monitors.get(index))
    else {
        return landings;
    };
    let stranded = |at: &Point| {
        monitors
            .iter()
            .zip(&desktop.fullscreen)
            .any(|(monitor, &taken)| taken && stands_on((at.x, at.y), monitor))
    };
    // Only the stranded and those already on the target are laid out, so a
    // sprite on another free display is not swept along.
    let picked: Vec<usize> = (0..sprites.len())
        .filter(|&index| {
            let at = &sprites[index].feet;
            stranded(at) || stands_on((at.x, at.y), target)
        })
        .collect();
    let picked_sprites: Vec<SpriteFootprint> = picked.iter().map(|&index| sprites[index]).collect();
    let centre = Point {
        x: target.x + target.width / 2.0,
        y: target.y + target.height / 2.0,
    };
    if let Some(planned) = bring_landings(&picked_sprites, monitors, floors, centre) {
        for (index, landing) in picked.into_iter().zip(planned) {
            landings[index] = landing;
        }
    }
    landings
}

fn sprite_span(width: f64) -> f64 {
    if width > 0.0 {
        width
    } else {
        EDGE_CLEARANCE
    }
}

/// Inset by the edge clearance. A narrower display shrinks the inset until the
/// sides meet.
fn foot_bounds(floor: &Rect) -> (f64, f64) {
    let inset = EDGE_CLEARANCE.min(floor.width.max(0.0) / 2.0);
    (floor.x + inset, floor.x + floor.width.max(0.0) - inset)
}

/// How far to slide the row so it does not stand on someone already there.
/// Right before left. `None` when no slide both fits and clears.
fn shift_off_stayers(
    xs: &[f64],
    spans: &[f64],
    stayers: &[(f64, f64)],
    left: f64,
    right: f64,
) -> Option<f64> {
    if stayers.is_empty() || row_clears(xs, spans, stayers) {
        return Some(0.0);
    }
    let room = (right - left).max(0.0);
    let mut delta = 1.0;
    while delta <= room {
        for shift in [delta, -delta] {
            let moved: Vec<f64> = xs.iter().map(|x| x + shift).collect();
            let inside = moved.iter().all(|x| *x >= left && *x <= right);
            if inside && row_clears(&moved, spans, stayers) {
                return Some(shift);
            }
        }
        delta += 1.0;
    }
    None
}

fn row_clears(xs: &[f64], spans: &[f64], stayers: &[(f64, f64)]) -> bool {
    xs.iter().zip(spans).all(|(x, span)| {
        stayers
            .iter()
            .all(|(sx, sw)| (x - sx).abs() >= (span + sw) / 2.0)
    })
}

#[cfg(test)]
mod tests;
