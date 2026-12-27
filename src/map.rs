use crate::scan::Tree;
use pulse_ui::{self as p, egui::*};

struct Tile {
    id: Option<u32>,
    bytes: u64,
    rect: Rect,
}

fn divide(tiles: &mut [Tile], rect: Rect) {
    if tiles.len() == 1 {
        tiles[0].rect = rect;
        return;
    }
    if tiles.is_empty() {
        return;
    }
    let total = tiles.iter().map(|tile| tile.bytes as f64).sum::<f64>();
    let mut sum = 0.;
    let mut mid = 0;
    while mid < tiles.len() - 1 && sum < total / 2. {
        sum += tiles[mid].bytes as f64;
        mid += 1;
    }
    let fraction = (sum / total) as f32;
    let (mut left, mut right) = (rect, rect);
    if rect.width() >= rect.height() {
        left.max.x = rect.left() + rect.width() * fraction;
        right.min.x = left.max.x;
    } else {
        left.max.y = rect.top() + rect.height() * fraction;
        right.min.y = left.max.y;
    }
    let (a, b) = tiles.split_at_mut(mid);
    divide(a, left);
    divide(b, right);
}

pub fn show(ui: &mut Ui, t: p::Palette, tree: &Tree, folder: u32) -> Option<u32> {
    let mut tiles: Vec<_> = tree
        .contents(folder)
        .iter()
        .take(16)
        .copied()
        .filter(|&id| tree.node(id).size > 0)
        .map(|id| Tile {
            id: Some(id),
            bytes: tree.node(id).size,
            rect: Rect::NOTHING,
        })
        .collect();
    let other = tree
        .node(folder)
        .size
        .saturating_sub(tiles.iter().map(|x| x.bytes).sum());
    if other > 0 {
        tiles.push(Tile {
            id: None,
            bytes: other,
            rect: Rect::NOTHING,
        });
    }
    if tiles.is_empty() {
        return None;
    }
    let height = (ui.available_height() * 0.42).clamp(94., 310.);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    divide(&mut tiles, rect);
    let mut chosen = None;
    for (index, tile) in tiles.iter().enumerate() {
        let r = tile.rect.shrink(2.);
        if !r.is_positive() {
            continue;
        }
        let text = tile
            .id
            .map(|id| tree.node(id).name.to_string_lossy())
            .unwrap_or_else(|| "Other entries".into());
        let size = p::bytes(tile.bytes);
        let response = ui.interact(
            r,
            ui.id().with(("map", index)),
            if tile.id.is_some() {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let color = t.series[index % t.series.len()];
        ui.painter().rect_filled(
            r,
            p::RADIUS,
            t.panel
                .lerp_to_gamma(color, if response.hovered() { 0.34 } else { 0.14 }),
        );
        ui.painter().rect_stroke(
            r,
            p::RADIUS,
            Stroke::new(1_f32, color.gamma_multiply(0.5)),
            StrokeKind::Inside,
        );
        if r.width() > 55. && r.height() > 27. {
            let mut line = r.shrink2(vec2(10., 0.));
            if r.height() > 55. {
                line.max.y = line.top() + r.height() * 0.5;
            }
            p::text(ui, line, &text, p::bold(p::BODY), t.ink, Align::Min);
            if r.height() > 55. {
                p::text(
                    ui,
                    line.translate(vec2(0., line.height())),
                    &size,
                    p::bold(p::CAPTION),
                    color,
                    Align::Min,
                );
            }
        }
        if response.clicked() {
            chosen = tile.id;
        }
        response.on_hover_text(format!("{text}\n{size}"));
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binary_partition_fills_wide_and_portrait_maps_proportionally() {
        for extent in [vec2(820., 210.), vec2(240., 760.)] {
            let r = Rect::from_min_size(Pos2::ZERO, extent);
            let mut tiles = [60, 25, 10, 5].map(|bytes| Tile {
                id: None,
                bytes,
                rect: Rect::NOTHING,
            });
            divide(&mut tiles, r);
            for t in tiles {
                assert!(r.contains_rect(t.rect));
                assert!((t.rect.area() / r.area() - t.bytes as f32 / 100.).abs() < 0.0001);
            }
        }
    }
}
