//! A small SVG path-data reader, for the interface icons. It turns `d="…"`
//! into absolute segments (relative commands, H/V and the S/T shorthands
//! resolved), which `win::gfx` hands to Direct2D. It reads the compact form
//! icon sets use: numbers run together (".5.5", "1-2"), arc flags without
//! separators ("a.5.5 0 0 1 .7.7" or "a1 1 0 011 1").

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    Move(f32, f32),
    Line(f32, f32),
    Cubic([f32; 2], [f32; 2], [f32; 2]),
    Quad([f32; 2], [f32; 2]),
    Arc { radius: [f32; 2], rotation: f32, large: bool, sweep: bool, to: [f32; 2] },
    Close,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn skip_separators(&mut self) {
        while self.at < self.bytes.len() && matches!(self.bytes[self.at], b' ' | b',' | b'\n' | b'\r' | b'\t') {
            self.at += 1;
        }
    }

    /// True when the next thing is a number (not a command letter or the end).
    fn has_number(&mut self) -> bool {
        self.skip_separators();
        self.at < self.bytes.len() && matches!(self.bytes[self.at], b'0'..=b'9' | b'.' | b'-' | b'+')
    }

    fn number(&mut self) -> Option<f32> {
        self.skip_separators();
        let start = self.at;
        let b = self.bytes;
        if self.at < b.len() && matches!(b[self.at], b'-' | b'+') {
            self.at += 1;
        }
        let mut dot = false;
        let mut digits = false;
        while self.at < b.len() {
            match b[self.at] {
                b'0'..=b'9' => digits = true,
                b'.' if !dot => dot = true,
                _ => break,
            }
            self.at += 1;
        }
        if digits && self.at < b.len() && matches!(b[self.at], b'e' | b'E') {
            let mark = self.at;
            self.at += 1;
            if self.at < b.len() && matches!(b[self.at], b'-' | b'+') {
                self.at += 1;
            }
            let exponent_start = self.at;
            while self.at < b.len() && b[self.at].is_ascii_digit() {
                self.at += 1;
            }
            if self.at == exponent_start {
                self.at = mark;
            }
        }
        if !digits {
            self.at = start;
            return None;
        }
        std::str::from_utf8(&b[start..self.at]).ok()?.parse().ok()
    }

    /// An arc flag: a single 0 or 1, which may touch the next number.
    fn flag(&mut self) -> Option<bool> {
        self.skip_separators();
        let flag = match self.bytes.get(self.at)? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.at += 1;
        Some(flag)
    }
}

/// Reads path data and replaces every arc with cubic curves, so the result
/// holds only moves, lines, curves and closes (some Direct2D versions draw
/// arcs badly).
pub fn parse_curves(data: &str) -> Option<Vec<Segment>> {
    let mut out = Vec::new();
    let mut pen = [0.0f32, 0.0];
    let mut start = pen;
    for segment in parse(data)? {
        match segment {
            Segment::Move(x, y) => {
                pen = [x, y];
                start = pen;
                out.push(segment);
            }
            Segment::Line(x, y) => {
                pen = [x, y];
                out.push(segment);
            }
            Segment::Cubic(_, _, to) | Segment::Quad(_, to) => {
                pen = to;
                out.push(segment);
            }
            Segment::Arc { radius, rotation, large, sweep, to } => {
                arc_to_cubics(pen, radius, rotation, large, sweep, to, &mut out);
                pen = to;
            }
            Segment::Close => {
                pen = start;
                out.push(segment);
            }
        }
    }
    Some(out)
}

/// The SVG arc from `from` to `to` as cubic curves, one per quarter turn or
/// less (SVG 1.1, appendix F.6: endpoint to centre parameterization).
fn arc_to_cubics(from: [f32; 2], radius: [f32; 2], rotation: f32, large: bool, sweep: bool, to: [f32; 2], out: &mut Vec<Segment>) {
    let (x1, y1, x2, y2) = (from[0] as f64, from[1] as f64, to[0] as f64, to[1] as f64);
    let (mut rx, mut ry) = (radius[0].abs() as f64, radius[1].abs() as f64);
    if (x1 - x2).abs() < 1e-9 && (y1 - y2).abs() < 1e-9 {
        return;
    }
    if rx < 1e-9 || ry < 1e-9 {
        out.push(Segment::Line(to[0], to[1]));
        return;
    }
    let phi = (rotation as f64).to_radians();
    let (sin, cos) = phi.sin_cos();
    let dx = (x1 - x2) / 2.0;
    let dy = (y1 - y2) / 2.0;
    let x1p = cos * dx + sin * dy;
    let y1p = -sin * dx + cos * dy;
    // Radii too small to reach are scaled up just enough.
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let k = lambda.sqrt();
        rx *= k;
        ry *= k;
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut coef = (num / den).max(0.0).sqrt();
    if large == sweep {
        coef = -coef;
    }
    let cxp = coef * rx * y1p / ry;
    let cyp = -coef * ry * x1p / rx;
    let cx = cos * cxp - sin * cyp + (x1 + x2) / 2.0;
    let cy = sin * cxp + cos * cyp + (y1 + y2) / 2.0;
    let angle = |ux: f64, uy: f64, vx: f64, vy: f64| {
        let a = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
        a
    };
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta = angle(1.0, 0.0, ux, uy);
    let mut delta = angle(ux, uy, vx, vy);
    if !sweep && delta > 0.0 {
        delta -= std::f64::consts::TAU;
    } else if sweep && delta < 0.0 {
        delta += std::f64::consts::TAU;
    }
    let pieces = (delta.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = delta / pieces as f64;
    let handle = 4.0 / 3.0 * (step / 4.0).tan();
    // A point on the ellipse at parameter t, and its derivative.
    let at = |t: f64| {
        let (st, ct) = t.sin_cos();
        let (px, py) = (rx * ct, ry * st);
        let (dx, dy) = (-rx * st, ry * ct);
        ([cos * px - sin * py + cx, sin * px + cos * py + cy], [cos * dx - sin * dy, sin * dx + cos * dy])
    };
    let mut t = theta;
    for i in 0..pieces {
        let (p0, d0) = at(t);
        let (mut p3, d3) = at(t + step);
        if i + 1 == pieces {
            p3 = [x2, y2];
        }
        let c1 = [(p0[0] + handle * d0[0]) as f32, (p0[1] + handle * d0[1]) as f32];
        let c2 = [(p3[0] - handle * d3[0]) as f32, (p3[1] - handle * d3[1]) as f32];
        out.push(Segment::Cubic(c1, c2, [p3[0] as f32, p3[1] as f32]));
        t += step;
    }
}

/// Reads path data. Returns `None` if it is malformed, so a broken icon is
/// left out rather than drawn wrongly.
pub fn parse(data: &str) -> Option<Vec<Segment>> {
    let mut r = Reader { bytes: data.as_bytes(), at: 0 };
    let mut out = Vec::new();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let (mut start_x, mut start_y) = (0.0f32, 0.0f32);
    // The last control point, for the S and T shorthands.
    let mut last_cubic: Option<[f32; 2]> = None;
    let mut last_quad: Option<[f32; 2]> = None;
    let mut command = 0u8;
    loop {
        r.skip_separators();
        if r.at >= r.bytes.len() {
            break;
        }
        let c = r.bytes[r.at];
        if c.is_ascii_alphabetic() {
            command = c;
            r.at += 1;
        } else if command == 0 {
            return None;
        }
        let relative = command.is_ascii_lowercase();
        let (ox, oy) = if relative { (x, y) } else { (0.0, 0.0) };
        match command.to_ascii_uppercase() {
            b'Z' => {
                out.push(Segment::Close);
                x = start_x;
                y = start_y;
                last_cubic = None;
                last_quad = None;
                // Z takes no numbers: a number after it would repeat nothing.
                command = 0;
                continue;
            }
            b'M' => {
                let (nx, ny) = (r.number()? + ox, r.number()? + oy);
                out.push(Segment::Move(nx, ny));
                x = nx;
                y = ny;
                start_x = nx;
                start_y = ny;
                // Further pairs after a move are lines.
                command = if relative { b'l' } else { b'L' };
                last_cubic = None;
                last_quad = None;
            }
            b'L' => {
                let (nx, ny) = (r.number()? + ox, r.number()? + oy);
                out.push(Segment::Line(nx, ny));
                x = nx;
                y = ny;
                last_cubic = None;
                last_quad = None;
            }
            b'H' => {
                x = r.number()? + ox;
                out.push(Segment::Line(x, y));
                last_cubic = None;
                last_quad = None;
            }
            b'V' => {
                y = r.number()? + oy;
                out.push(Segment::Line(x, y));
                last_cubic = None;
                last_quad = None;
            }
            b'C' => {
                let c1 = [r.number()? + ox, r.number()? + oy];
                let c2 = [r.number()? + ox, r.number()? + oy];
                let to = [r.number()? + ox, r.number()? + oy];
                out.push(Segment::Cubic(c1, c2, to));
                last_cubic = Some(c2);
                last_quad = None;
                x = to[0];
                y = to[1];
            }
            b'S' => {
                let c1 = last_cubic.map_or([x, y], |c| [2.0 * x - c[0], 2.0 * y - c[1]]);
                let c2 = [r.number()? + ox, r.number()? + oy];
                let to = [r.number()? + ox, r.number()? + oy];
                out.push(Segment::Cubic(c1, c2, to));
                last_cubic = Some(c2);
                last_quad = None;
                x = to[0];
                y = to[1];
            }
            b'Q' => {
                let c = [r.number()? + ox, r.number()? + oy];
                let to = [r.number()? + ox, r.number()? + oy];
                out.push(Segment::Quad(c, to));
                last_quad = Some(c);
                last_cubic = None;
                x = to[0];
                y = to[1];
            }
            b'T' => {
                let c = last_quad.map_or([x, y], |q| [2.0 * x - q[0], 2.0 * y - q[1]]);
                let to = [r.number()? + ox, r.number()? + oy];
                out.push(Segment::Quad(c, to));
                last_quad = Some(c);
                last_cubic = None;
                x = to[0];
                y = to[1];
            }
            b'A' => {
                let radius = [r.number()?.abs(), r.number()?.abs()];
                let rotation = r.number()?;
                let large = r.flag()?;
                let sweep = r.flag()?;
                let to = [r.number()? + ox, r.number()? + oy];
                out.push(Segment::Arc { radius, rotation, large, sweep, to });
                last_cubic = None;
                last_quad = None;
                x = to[0];
                y = to[1];
            }
            _ => return None,
        }
        // Repeated numbers continue the same command.
        if !r.has_number() {
            r.skip_separators();
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_numbers_and_flags() {
        // From the Fluent "search" icon.
        let path = parse("M13.73 14.44a6.5 6.5 0 1 1 .7-.7l3.42 3.4a.5.5 0 0 1-.63.77l-.07-.06zm-.71-.71A5.5 5.5 0 0 0 15 9.5").unwrap();
        assert_eq!(path[0], Segment::Move(13.73, 14.44));
        match path[1] {
            Segment::Arc { radius, large, sweep, to, .. } => {
                assert_eq!(radius, [6.5, 6.5]);
                assert!(large && sweep);
                assert!((to[0] - 14.43).abs() < 1e-4 && (to[1] - 13.74).abs() < 1e-4);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(path[2], Segment::Line(13.73 + 0.7 + 3.42, 14.44 - 0.7 + 3.4));
        assert_eq!(path[5], Segment::Close);
        // After Z the pen is back at the start, so the relative move is from there.
        assert_eq!(path[6], Segment::Move(13.73 - 0.71, 14.44 - 0.71));
        assert!(matches!(path[7], Segment::Arc { large: false, sweep: false, .. }));
    }

    #[test]
    fn packed_arc_flags() {
        let path = parse("M0 0a1 1 0 011 1").unwrap();
        assert_eq!(path[1], Segment::Arc { radius: [1.0, 1.0], rotation: 0.0, large: false, sweep: true, to: [1.0, 1.0] });
    }

    #[test]
    fn shorthands_and_repeats() {
        let path = parse("M1 1 2 2h3v-1c1 0 2 1 2 2s1 2 2 2").unwrap();
        assert_eq!(path[1], Segment::Line(2.0, 2.0));
        assert_eq!(path[2], Segment::Line(5.0, 2.0));
        assert_eq!(path[3], Segment::Line(5.0, 1.0));
        assert_eq!(path[4], Segment::Cubic([6.0, 1.0], [7.0, 2.0], [7.0, 3.0]));
        // S reflects the last control point (7,2) about (7,3).
        assert_eq!(path[5], Segment::Cubic([7.0, 4.0], [8.0, 5.0], [9.0, 5.0]));
        assert_eq!(parse("M1e1-2E-1 L3,4").unwrap()[0], Segment::Move(10.0, -0.2));
    }

    #[test]
    fn arcs_become_curves() {
        // A half circle of radius 1 from (0,0) to (2,0), sweeping clockwise (y down): through (1,-1).
        let path = parse_curves("M0 0A1 1 0 0 1 2 0").unwrap();
        assert_eq!(path.len(), 3);
        let Segment::Cubic(_, _, mid) = path[1] else { panic!() };
        assert!((mid[0] - 1.0).abs() < 1e-4 && (mid[1] + 1.0).abs() < 1e-4, "{mid:?}");
        let Segment::Cubic(_, _, end) = path[2] else { panic!() };
        assert_eq!(end, [2.0, 0.0]);
        // The other sweep goes through (1,1).
        let Segment::Cubic(_, _, mid) = parse_curves("M0 0A1 1 0 0 0 2 0").unwrap()[1] else { panic!() };
        assert!((mid[1] - 1.0).abs() < 1e-4, "{mid:?}");
        assert!(!parse_curves(crate::icons::Icon::Settings.path()).unwrap().iter().any(|s| matches!(s, Segment::Arc { .. })));
    }

    #[test]
    fn rejects_bad_data() {
        assert_eq!(parse("1 2"), None);
        assert_eq!(parse("M1"), None);
        assert_eq!(parse("M0 0 X1 2"), None);
    }
}

/// Writes segments back as SVG path data (absolute commands), for checking.
pub fn to_svg(segments: &[Segment]) -> String {
    let mut s = String::new();
    for segment in segments {
        match *segment {
            Segment::Move(x, y) => s += &format!("M{x} {y}"),
            Segment::Line(x, y) => s += &format!("L{x} {y}"),
            Segment::Cubic(a, b, c) => s += &format!("C{} {} {} {} {} {}", a[0], a[1], b[0], b[1], c[0], c[1]),
            Segment::Quad(a, b) => s += &format!("Q{} {} {} {}", a[0], a[1], b[0], b[1]),
            Segment::Arc { radius, rotation, large, sweep, to } => {
                s += &format!("A{} {} {} {} {} {} {}", radius[0], radius[1], rotation, large as u8, sweep as u8, to[0], to[1])
            }
            Segment::Close => s += "Z",
        }
    }
    s
}
