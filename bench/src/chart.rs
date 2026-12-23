//! Four kinds of charts as static SVG: ranges, stacks, bars and curves.

use std::fmt::Write;

const WIDTH: f64 = 760.0;
/// The room for the names on the left, and for the values on the right.
const LEFT: f64 = 176.0;
const RIGHT: f64 = 64.0;
const ROW: f64 = 34.0;
const INK: &str = "#191919";
const SOFT: &str = "#666666";
const GRID: &str = "#e4e4e4";
const PAPER: &str = "#ffffff";
const OWN: &str = "#257de0";
const OTHER: &str = "#8a8a8a";
/// The order is fixed: neighbors differ for people with a color vision deficiency too.
const COLORS: [&str; 5] = ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac"];

/// One line of the coverage chart, in percent.
pub struct Range {
    pub name: String,
    pub strict: f64,
    pub adapted: f64,
    pub interval: (f64, f64),
    pub own: bool,
}

pub struct Bar {
    pub name: String,
    pub value: f64,
    pub own: bool,
}

pub struct Curve {
    pub name: String,
    /// Sorted.
    pub values: Vec<f64>,
}

struct Svg {
    text: String,
    height: f64,
}

impl Svg {
    fn new(title: &str, height: f64) -> Svg {
        let mut svg = Svg {
            text: String::new(),
            height,
        };
        let title = escape(title);
        let _ = write!(
            svg.text,
            "<title>{title}</title>\n<rect width=\"{WIDTH}\" height=\"{height}\" fill=\"{PAPER}\"/>\n"
        );
        svg.label(16.0, 26.0, "start", INK, &title);
        svg
    }

    fn label(&mut self, x: f64, y: f64, anchor: &str, color: &str, text: &str) {
        let _ = writeln!(
            self.text,
            "<text x=\"{x:.1}\" y=\"{y:.1}\" text-anchor=\"{anchor}\" fill=\"{color}\">{text}</text>"
        );
    }

    fn line(&mut self, from: (f64, f64), to: (f64, f64), color: &str, width: f64) {
        let _ = writeln!(
            self.text,
            "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"{color}\" stroke-width=\"{width}\"/>",
            from.0, from.1, to.0, to.1
        );
    }

    fn dot(&mut self, x: f64, y: f64, fill: &str, stroke: &str) {
        let _ = writeln!(
            self.text,
            "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"5\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"2\"/>"
        );
    }

    /// A bar that starts at `x`, with round corners at its end when `last`.
    fn bar(&mut self, x: f64, y: f64, width: f64, color: &str, last: bool) {
        let r = if last { width.min(4.0) } else { 0.0 };
        let straight = width - r;
        let _ = writeln!(
            self.text,
            "<path d=\"M{x:.1} {y:.1}h{straight:.1}q{r} 0 {r} {r}v{:.1}q0 {r} -{r} {r}h-{straight:.1}z\" fill=\"{color}\"/>",
            20.0 - 2.0 * r
        );
    }

    /// Color and name of each series, in one line.
    fn legend(&mut self, y: f64, series: &[(&str, &str)]) {
        let mut x = 16.0;
        for (name, color) in series {
            let _ = writeln!(
                self.text,
                "<rect x=\"{x:.1}\" y=\"{:.1}\" width=\"12\" height=\"12\" rx=\"2\" fill=\"{color}\"/>",
                y - 10.0
            );
            self.label(x + 18.0, y, "start", SOFT, &escape(name));
            x += 40.0 + 7.0 * name.len() as f64;
        }
    }

    /// The vertical lines from 0 to 100 %, with their numbers below.
    fn percent_grid(&mut self, top: f64) {
        let bottom = self.height - 30.0;
        for part in [0.0, 25.0, 50.0, 75.0, 100.0] {
            let x = percent_x(part);
            self.line((x, top), (x, bottom), GRID, 1.0);
            self.label(x, bottom + 18.0, "middle", SOFT, &format!("{part} %"));
        }
    }

    fn end(self) -> String {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {WIDTH} {h}\" width=\"{WIDTH}\" height=\"{h}\" role=\"img\" font-family=\"system-ui, 'Segoe UI', sans-serif\" font-size=\"13\">\n{}</svg>\n",
            self.text,
            h = self.height
        )
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

fn percent_x(percent: f64) -> f64 {
    LEFT + (WIDTH - LEFT - RIGHT) * percent / 100.0
}

pub fn ranges(part: &str, rows: &[Range]) -> String {
    let top = 74.0;
    let title =
        format!("{part}: shaders whose WGSL naga and Tint accept, for HLSL that DXC accepts");
    let mut svg = Svg::new(&title, top + ROW * rows.len() as f64 + 34.0);
    svg.dot(22.0, 46.0, PAPER, OTHER);
    svg.label(34.0, 50.0, "start", SOFT, "strict");
    svg.dot(92.0, 46.0, OTHER, PAPER);
    svg.label(104.0, 50.0, "start", SOFT, "adapted");
    svg.line((172.0, 46.0), (196.0, 46.0), OTHER, 2.0);
    svg.label(
        204.0,
        50.0,
        "start",
        SOFT,
        "95 % interval over the projects, adapted",
    );
    svg.percent_grid(top - 8.0);
    for (i, row) in rows.iter().enumerate() {
        let y = top + ROW * i as f64 + 12.0;
        let color = if row.own { OWN } else { OTHER };
        svg.label(LEFT - 14.0, y + 4.0, "end", INK, &escape(&row.name));
        let (low, high) = row.interval;
        svg.line((percent_x(low), y), (percent_x(high), y), color, 2.0);
        svg.dot(percent_x(row.strict), y, PAPER, color);
        svg.dot(percent_x(row.adapted), y, color, PAPER);
        let value = format!("{:.1} %", row.adapted);
        svg.label(WIDTH - 8.0, y + 4.0, "end", INK, &value);
    }
    svg.end()
}

pub fn stacks(rows: &[(String, [usize; 5])]) -> String {
    let names = [
        "both accept",
        "one accepts",
        "no WGSL",
        "both reject",
        "crash or timeout",
    ];
    let top = 74.0;
    let title =
        "Development part: what happens to each shader in the best step, for HLSL that DXC accepts";
    let mut svg = Svg::new(title, top + ROW * rows.len() as f64 + 34.0);
    let series: Vec<(&str, &str)> = names.into_iter().zip(COLORS).collect();
    svg.legend(50.0, &series);
    svg.percent_grid(top - 8.0);
    for (i, (name, parts)) in rows.iter().enumerate() {
        let y = top + ROW * i as f64;
        svg.label(LEFT - 14.0, y + 14.0, "end", INK, &escape(name));
        let all = parts.iter().sum::<usize>().max(1) as f64;
        let last = parts.iter().rposition(|p| *p > 0);
        let mut x = LEFT;
        for (n, part) in parts.iter().enumerate() {
            let width = (WIDTH - LEFT - RIGHT) * *part as f64 / all;
            // The gap of 2 between two parts is taken from the first of them.
            let gap = if last == Some(n) { 0.0 } else { 2.0 };
            if width > gap {
                svg.bar(x, y, width - gap, COLORS[n], last == Some(n));
            }
            x += width;
        }
        let value = format!("{:.1} %", 100.0 * parts[0] as f64 / all);
        svg.label(WIDTH - 8.0, y + 14.0, "end", INK, &value);
    }
    svg.end()
}

pub fn bars(title: &str, rows: &[Bar]) -> String {
    let top = 48.0;
    let mut svg = Svg::new(title, top + ROW * rows.len() as f64 + 8.0);
    let most = rows.iter().map(|b| b.value).fold(0.0, f64::max);
    for (i, row) in rows.iter().enumerate() {
        let y = top + ROW * i as f64;
        svg.label(LEFT - 14.0, y + 14.0, "end", INK, &escape(&row.name));
        let width = (WIDTH - LEFT - RIGHT - 16.0) * row.value / most;
        let color = if row.own { OWN } else { OTHER };
        svg.bar(LEFT, y, width.max(1.0), color, true);
        let value = format!("{:.1} ms", row.value);
        svg.label(LEFT + width + 8.0, y + 14.0, "start", INK, &value);
    }
    svg.line((LEFT, top - 6.0), (LEFT, svg.height - 8.0), GRID, 1.0);
    svg.end()
}

/// The part of the shaders that a compiler finishes within a time, on a logarithmic axis.
pub fn curves(title: &str, curves: &[Curve]) -> String {
    assert!(curves.len() <= COLORS.len(), "a curve has no color");
    let (left, top, bottom) = (64.0, 74.0, 354.0);
    let mut svg = Svg::new(title, 400.0);
    let series = curves
        .iter()
        .zip(COLORS)
        .map(|(c, color)| (c.name.as_str(), color));
    svg.legend(50.0, &series.collect::<Vec<_>>());
    let ends = curves
        .iter()
        .flat_map(|c| [c.values.first(), c.values.last()]);
    let ends: Vec<f64> = ends.flatten().map(|v| v.log10()).collect();
    let low = ends.iter().copied().fold(f64::INFINITY, f64::min).floor();
    let high = ends
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max)
        .ceil();
    let x = |ms: f64| left + (WIDTH - left - 24.0) * (ms.log10() - low) / (high - low).max(1.0);
    let y = |part: f64| bottom - (bottom - top) * part;
    for part in [0.0, 0.25, 0.5, 0.75, 1.0] {
        svg.line((left, y(part)), (WIDTH - 24.0, y(part)), GRID, 1.0);
        svg.label(
            left - 8.0,
            y(part) + 4.0,
            "end",
            SOFT,
            &format!("{:.0} %", 100.0 * part),
        );
    }
    if low.is_finite() && high.is_finite() {
        for power in low as i32..=high as i32 {
            let at = x(10_f64.powi(power));
            svg.line((at, top), (at, bottom), GRID, 1.0);
            let ms = format!("{} ms", 10_f64.powi(power));
            svg.label(at, bottom + 20.0, "middle", SOFT, &ms);
        }
    }
    for (curve, color) in curves.iter().zip(COLORS) {
        let n = curve.values.len() as f64;
        let points = curve.values.iter().enumerate();
        let points = points.map(|(i, v)| format!("{:.1},{:.1}", x(*v), y((i + 1) as f64 / n)));
        let _ = writeln!(
            svg.text,
            "<polyline points=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"2\" stroke-linejoin=\"round\"/>",
            points.collect::<Vec<_>>().join(" ")
        );
    }
    svg.end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chart_of_nothing_is_still_a_chart() {
        for svg in [
            ranges("a", &[]),
            stacks(&[]),
            bars("a & b", &[]),
            curves("c", &[]),
        ] {
            assert!(svg.starts_with("<svg") && svg.ends_with("</svg>\n"));
            assert!(!svg.contains("NaN") && !svg.contains("inf"));
        }
    }
}
