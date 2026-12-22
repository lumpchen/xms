//! A chart's own outline and shadow, and its plot area's (xms port): the chart area's and plot
//! area's `c:spPr` outline and outer shadow, drawn around their boxes.
//!
//! Kept apart from `chart.rs` so syncing with upstream only touches the call sites there.

use super::*;
use deckcraft_model::style::{Effects, Line};
use deckcraft_model::{Shape, ShapeKind};

/// The chart area (the whole chart) with its outline and shadow.
pub(super) fn chart_area(ctx: &mut RenderContext, rctx: &Ctx, m: Affine, (w, h): (f64, f64), c: &Chart) {
    extras(ctx, rctx, m, Rect::new(0.0, 0.0, w, h), c.frame.chart_line.as_ref(), c.frame.chart_effects.as_ref());
}

/// The plot area's box: where the file places it (`c:manualLayout`), else `area`; with its
/// outline and shadow.
pub(super) fn plot_area(ctx: &mut RenderContext, rctx: &Ctx, m: Affine, (w, h): (f64, f64), c: &Chart, area: Rect) -> Rect {
    let plot = c.frame.plot_layout.map_or(area, |[x, y, lw, lh]| Rect::new(w * x, h * y, w * (x + lw), h * (y + lh)));
    extras(ctx, rctx, m, plot, c.frame.plot_line.as_ref(), c.frame.plot_effects.as_ref());
    plot
}

/// Does a chart's chart area or plot area cast a shadow? It is blurred, which needs filters.
pub(crate) fn has_shadow(s: &Shape) -> bool {
    let ShapeKind::Chart(c) = &s.kind else { return false };
    let series = c.series.iter().filter_map(|s| s.pie.effects.as_ref());
    [&c.frame.chart_effects, &c.frame.plot_effects].into_iter().flatten().chain(series).any(|e| e.outer_shadow.is_some())
}

/// The outline and the outer shadow of a box `r`. An area with no fill casts the shadow of its
/// edge: a soft halo fading outward from the edge, the inside left alone, as PowerPoint draws it.
fn extras(ctx: &mut RenderContext, rctx: &Ctx, m: Affine, r: Rect, line: Option<&Line>, fx: Option<&Effects>) {
    if let Some(sh) = fx.and_then(|e| e.outer_shadow.as_ref()) {
        let c = rctx.color(&sh.color, None);
        let k = crate::scale_of(m);
        let dir = sh.dir.to_radians();
        let d = kurbo::Vec2::new(dir.cos(), dir.sin()) * sh.dist;
        let reach = r.width().max(r.height());
        let mut outside = r.inflate(reach, reach).to_path(0.1);
        outside.extend(r.to_path(0.1).iter());
        ctx.set_transform(m);
        ctx.set_fill_rule(vello_cpu::peniko::Fill::EvenOdd);
        ctx.push_clip_layer(&outside);
        ctx.set_fill_rule(vello_cpu::peniko::Fill::NonZero);
        ctx.set_transform(Affine::IDENTITY);
        // Wider than a shape's shadow: a chart's frame fades out further.
        ctx.push_layer(None, None, Some((c.a as f32) / 255.0), None, Some(crate::geometry::blur(sh.blur / 1.6 * k)));
        // The shadow's box is scaled about its centre (`sx`, `sy`) and moved by the distance.
        let about = r.center().to_vec2();
        ctx.set_transform(m * Affine::translate(d) * Affine::translate(about) * Affine::scale_non_uniform(sh.sx, sh.sy) * Affine::translate(-about));
        ctx.set_paint(color(c.with_alpha(255), 1.0));
        ctx.fill_path(&r.to_path(0.1));
        ctx.pop_layer();
        ctx.pop_layer();
    }
    if let Some(l) = line
        && let Some(Fill::Solid { color: cc }) = l.fill.as_ref()
    {
        let width = l.width.unwrap_or(0.75).clamp(0.0, 20.0);
        if width > 0.0 {
            ctx.set_transform(m);
            ctx.set_paint(color(rctx.color(cc, None), 1.0));
            ctx.set_stroke(kurbo::Stroke::new(width));
            ctx.stroke_path(&r.to_path(0.1));
        }
    }
}

#[cfg(test)]
mod tests {
    use deckcraft_geom::Xfrm;
    use deckcraft_model::chart::{Chart, ChartType};
    use deckcraft_model::style::{ColorRef, Effects, Fill, Line, Shadow};
    use deckcraft_model::{Presentation, Shape, ShapeId, ShapeKind};

    use crate::{RenderOpts, render_slide};

    fn render(c: Chart) -> crate::Image {
        let panel = Shape {
            id: ShapeId(7),
            xfrm: Some(Xfrm::new(0.0, 0.0, 960.0, 540.0)),
            fill: Some(Fill::solid(ColorRef::rgb(deckcraft_color::Rgba::rgb(0, 160, 0)))),
            ..Default::default()
        };
        let chart = Shape { id: ShapeId(8), xfrm: Some(Xfrm::new(0.0, 0.0, 960.0, 540.0)), kind: ShapeKind::Chart(Box::new(c)), ..Default::default() };
        let mut p = Presentation::default();
        std::sync::Arc::make_mut(&mut p.slides[0]).shapes = vec![panel, chart];
        render_slide(&p, 0, &RenderOpts { scale: 1.0, ..Default::default() })
    }

    fn pie() -> Chart {
        let mut c = Chart::sample(ChartType::Pie);
        c.title = None;
        c.legend = None;
        c.series.truncate(1);
        c.categories = vec!["A".into()];
        c.series[0].values = vec![Some(1.0)];
        c.frame.plot_layout = Some([0.1, 0.1, 0.8, 0.8]);
        c
    }

    #[test]
    fn the_plot_area_gets_its_outline_at_the_box_the_file_gives_it() {
        let mut c = pie();
        c.frame.plot_line = Some(Line::solid(ColorRef::rgb(deckcraft_color::Rgba::rgb(0, 0, 255)), 2.0));
        let img = render(c);
        // The plot box is x 96..864 of the 960 wide chart.
        assert_eq!(img.pixel(96, 270)[..3], [0, 0, 255], "the left edge carries the outline");
    }

    #[test]
    fn a_plot_area_shadow_is_a_halo_outside_its_box() {
        let mut c = pie();
        c.frame.plot_effects = Some(Effects {
            outer_shadow: Some(Shadow {
                color: ColorRef::rgb(deckcraft_color::Rgba::rgb(0, 0, 0).with_alpha(102)),
                blur: 5.0,
                dist: 0.0,
                dir: 0.0,
                inner: false,
                sx: 1.02,
                sy: 1.02,
                kx: 0.0,
                ky: 0.0,
                align: "ctr".into(),
                rotate_with_shape: false,
            }),
            ..Default::default()
        });
        let panel_shape = Shape { id: ShapeId(8), kind: ShapeKind::Chart(Box::new(c.clone())), ..Default::default() };
        assert!(super::has_shadow(&panel_shape));
        let img = render(c);
        let (near, far) = (img.pixel(93, 270)[1], img.pixel(60, 270)[1]);
        assert!(near < 150, "dark just outside the edge: {near}");
        assert!(near < far, "and fading outward: {near} then {far}");
        assert_eq!(img.pixel(40, 270)[..3], [0, 160, 0], "nothing far away");
        assert_eq!(img.pixel(106, 270)[..3], [0, 160, 0], "and nothing over the inside of the box");
    }
}
