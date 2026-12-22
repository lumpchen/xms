//! Pie and doughnut details the craft chart model does not carry, read from the chart's own XML
//! (`Chart::raw`) the way `apply_series_dlbls_delete` does: a slice's own outline, empty slices,
//! explosion, and the first slice's angle.
//!
//! xms port: kept in its own file so syncing with upstream stays a matter of the few hook lines in
//! `convert.rs` (`series_from`, `chart_from`).

use craft_drawingml::part::{Rel, Source};
use craft_xml::Local;
use deckcraft_model::chart as dm_chart;
use deckcraft_model::style as dm_style;

/// A source with no relationships: outlines and solid fills never need one.
struct NoRels;

impl Source for NoRels {
    fn rel(&self, _id: &str) -> Option<Rel> {
        None
    }
    fn media(&mut self, _target: &str, _external: bool) -> Option<craft_pptx::MediaId> {
        None
    }
}

fn val(el: &craft_xml::El, name: &str) -> Option<f64> {
    el.child(Local(name)).and_then(|e| e.attr_local("val")).and_then(|v| v.trim().parse::<f64>().ok())
}

fn flag(d: &craft_xml::El, name: &str) -> bool {
    d.child(Local(name)).is_some_and(|v| v.attr_local("val").and_then(craft_xml::value::to_bool).unwrap_or(true))
}

/// The default run properties of a `c:txPr` under `e`: colour, bold, size in points.
fn text_look(e: &craft_xml::El) -> (Option<dm_style::ColorRef>, Option<bool>, Option<f64>) {
    let Some(d) = e.child(Local("txPr")).and_then(|t| t.find(Local("defRPr"))) else { return (None, None, None) };
    let color = d.child(Local("solidFill")).and_then(craft_drawingml::read::color).map(super::color_ref_from);
    let bold = d.attr_local("b").and_then(craft_xml::value::to_bool);
    let size = d.attr_local("sz").and_then(|s| s.parse::<f64>().ok()).filter(|s| s.is_finite() && *s > 0.0).map(|s| (s / 100.0).clamp(1.0, 400.0));
    (color, bold, size)
}

/// What a series' `c:dLbls` shows and how it looks; a series that shows only percents or names
/// still has labels.
fn read_labels(d: &craft_xml::El, dst: &mut dm_chart::Series) {
    let (color, bold, size) = text_look(d);
    let l = &mut dst.pie.labels;
    l.percent = flag(d, "showPercent");
    l.category = flag(d, "showCatName");
    l.value = flag(d, "showVal");
    l.separator = d.child(Local("separator")).map(|s| s.text().into_owned()).filter(|s| !s.is_empty());
    l.position = d.child(Local("dLblPos")).and_then(|p| p.attr_local("val")).map(str::to_string);
    l.number_format = d
        .child(Local("numFmt"))
        .filter(|n| n.attr_local("sourceLinked") != Some("1"))
        .and_then(|n| n.attr_local("formatCode"))
        .map(str::to_string);
    (l.color, l.bold, l.size) = (color, bold, size);
    l.point_colors = d.children(Local("dLbl")).filter_map(|e| Some((val(e, "idx")? as usize, text_look(e).0?))).take(1000).collect();
    if !flag(d, "delete") && (l.percent || l.category || l.value) {
        dst.data_labels = Some(true);
    }
}

/// The outline and effects in a `c:spPr`.
fn sp_look(sp: &craft_xml::El) -> (Option<dm_style::Line>, Option<dm_style::Effects>) {
    let line = sp.child(Local("ln")).map(|ln| super::line_from(craft_drawingml::read::line(&mut NoRels, ln)));
    let fx = sp.child(Local("effectLst")).map(|e| super::effects_from(craft_drawingml::read::effects(e))).filter(|e| !e.is_empty());
    (line, fx)
}

/// The chart area's and plot area's outline and effects, and the plot area's own box
/// (`c:manualLayout` with edge-mode x, y, w, h).
fn read_frame(root: &craft_xml::El, pa: &craft_xml::El, chart: &mut dm_chart::Chart) {
    let f = &mut chart.frame;
    if let Some(sp) = root.child(Local("spPr")) {
        (f.chart_line, f.chart_effects) = sp_look(sp);
    }
    if let Some(sp) = pa.child(Local("spPr")) {
        (f.plot_line, f.plot_effects) = sp_look(sp);
    }
    if let Some(ml) = pa.path(&[Local("layout"), Local("manualLayout")]) {
        let edge = |m: &str| ml.child(Local(m)).and_then(|e| e.attr_local("val")).is_none_or(|v| v == "edge");
        if edge("xMode") && edge("yMode") {
            if let (Some(x), Some(y), Some(w), Some(h)) = (val(ml, "x"), val(ml, "y"), val(ml, "w"), val(ml, "h"))
                && w > 0.0
                && h > 0.0
                && x >= 0.0
                && y >= 0.0
                && x + w <= 1.0001
                && y + h <= 1.0001
            {
                f.plot_layout = Some([x, y, w, h]);
            }
        }
    }
}

/// Fill in the pie details of `chart` from its XML `raw`.
pub(super) fn apply(raw: &str, chart: &mut dm_chart::Chart) {
    let Ok(root) = craft_drawingml::xmlx::parse(raw.as_bytes()) else { return };
    let Some(pa) = root.path(&[Local("chart"), Local("plotArea")]) else { return };
    read_frame(&root, &pa, chart);
    let groups: Vec<_> = pa.elements().collect();
    if let Some(a) = groups.iter().find_map(|g| val(g, "firstSliceAng")) {
        chart.first_slice_angle = a.rem_euclid(360.0);
    }
    let sers = groups.iter().flat_map(|g| g.children(Local("ser")));
    for (ser, dst) in sers.zip(chart.series.iter_mut()) {
        if let Some(e) = val(ser, "explosion") {
            dst.pie.explosion = e.clamp(0.0, 400.0);
        }
        if let Some(sp) = ser.child(Local("spPr")) {
            dst.pie.effects = sp_look(sp).1;
        }
        if let Some(d) = ser.child(Local("dLbls")) {
            read_labels(d, dst);
        }
        for dp in ser.children(Local("dPt")) {
            let Some(i) = val(dp, "idx").map(|i| i as usize) else { continue };
            if let Some(e) = val(dp, "explosion") {
                dst.pie.point_explosions.push((i, e.clamp(0.0, 400.0)));
            }
            let Some(sp) = dp.child(Local("spPr")) else { continue };
            if sp.child(Local("noFill")).is_some() {
                dst.pie.empty_points.push(i);
            }
            if let Some(ln) = sp.child(Local("ln")) {
                let line = craft_drawingml::read::line(&mut NoRels, ln);
                dst.pie.point_lines.push((i, super::line_from(line)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explosion_outlines_and_empty_slices_are_read_from_the_chart_xml() {
        let raw = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:plotArea><c:doughnutChart><c:ser><c:idx val="0"/><c:explosion val="12"/><c:dPt><c:idx val="1"/><c:explosion val="30"/><c:spPr><a:noFill/><a:ln w="19050"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln></c:spPr></c:dPt></c:ser><c:firstSliceAng val="90"/></c:doughnutChart></c:plotArea></c:chart></c:chartSpace>"#;
        let mut c = dm_chart::Chart { series: vec![dm_chart::Series::default()], ..Default::default() };
        apply(raw, &mut c);
        assert_eq!(c.first_slice_angle, 90.0);
        let p = &c.series[0].pie;
        assert_eq!(p.explosion, 12.0);
        assert_eq!(p.point_explosions, vec![(1, 30.0)]);
        assert_eq!(p.empty_points, vec![1]);
        assert_eq!(p.point_lines.len(), 1);
        assert_eq!(p.point_lines[0].1.width, Some(1.5));
    }

    #[test]
    fn chart_and_plot_area_outline_shadow_and_layout_are_read() {
        let raw = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:plotArea><c:layout><c:manualLayout><c:layoutTarget val="inner"/><c:xMode val="edge"/><c:yMode val="edge"/><c:x val="0.1"/><c:y val="0.2"/><c:w val="0.5"/><c:h val="0.6"/></c:manualLayout></c:layout><c:pieChart><c:ser><c:idx val="0"/></c:ser></c:pieChart><c:spPr><a:ln w="12700"><a:solidFill><a:srgbClr val="0000FF"/></a:solidFill></a:ln><a:effectLst><a:outerShdw blurRad="63500" dist="0" dir="0"><a:srgbClr val="000000"><a:alpha val="40000"/></a:srgbClr></a:outerShdw></a:effectLst></c:spPr></c:plotArea></c:chart><c:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln></c:spPr></c:chartSpace>"#;
        let mut c = dm_chart::Chart { series: vec![dm_chart::Series::default()], ..Default::default() };
        apply(raw, &mut c);
        assert_eq!(c.frame.plot_layout, Some([0.1, 0.2, 0.5, 0.6]));
        assert!(c.frame.plot_line.is_some() && c.frame.chart_line.is_some());
        assert!(c.frame.plot_effects.is_some_and(|e| e.outer_shadow.is_some()));
        assert!(c.frame.chart_effects.is_none());
    }

    #[test]
    fn data_labels_that_show_only_percent_and_name_are_read() {
        let raw = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:plotArea><c:pieChart><c:ser><c:idx val="0"/><c:dLbls><c:numFmt formatCode="0.0%" sourceLinked="0"/><c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="1400" b="1"><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill></a:defRPr></a:pPr></a:p></c:txPr><c:dLblPos val="outEnd"/><c:showLegendKey val="0"/><c:showVal val="0"/><c:showCatName val="1"/><c:showSerName val="0"/><c:showPercent val="1"/><c:separator>; </c:separator></c:dLbls></c:ser></c:pieChart></c:plotArea></c:chart></c:chartSpace>"#;
        let mut c = dm_chart::Chart { series: vec![dm_chart::Series { data_labels: Some(false), ..Default::default() }], ..Default::default() };
        apply(raw, &mut c);
        let s = &c.series[0];
        assert_eq!(s.data_labels, Some(true), "percent and name labels are labels");
        let l = &s.pie.labels;
        assert!(l.percent && l.category && !l.value);
        assert_eq!(l.separator.as_deref(), Some("; "));
        assert_eq!(l.position.as_deref(), Some("outEnd"));
        assert_eq!(l.number_format.as_deref(), Some("0.0%"));
        assert_eq!((l.size, l.bold), (Some(14.0), Some(true)));
        assert!(l.color.is_some());
    }
}
