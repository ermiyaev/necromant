//! Find the sheet of paper in a photo: the four corners of the document, in
//! picture fractions, so the crop screen opens on the real page instead of the
//! whole frame.
//!
//! No OpenCV: a Sobel gradient, a Hough transform and a quadrilateral check are
//! enough for a sheet on a desk, and they keep the phone library small. When the
//! lines are not trusted, the largest bright region is tried as a fallback.
//! Everything runs on a copy no larger than 480 px on the long side; the caller
//! gets fractions, so its own resolution does not matter.

/// Longer side of the working copy. The quad is normalised, so this only sets
/// how fine the search is; 480 keeps a detection under a few tens of ms.
const WORK_SIDE: usize = 480;

/// `width × height` greyscale, 0 = black. Returns `x0,y0,…,x3,y3` clockwise
/// from the top-left corner, or `None` when no sheet is found.
pub fn detect_document(width: u32, height: u32, gray: &[u8]) -> Option<[f32; 8]> {
    let (w, h) = (width as usize, height as usize);
    if w < 24 || h < 24 || gray.len() < w * h {
        return None;
    }
    let (w, h, px) = shrink(w, h, gray, WORK_SIDE);
    let smooth = blur3(&px, w, h);
    let mag = sobel(&smooth, w, h);
    let edges = edge_points(&mag, w, h);
    let hough = hough_quad(&edges, w, h);
    let bright = bright_quad(&smooth, w, h);
    if std::env::var_os("DETECT_DEBUG").is_some() {
        eprintln!("hough={hough:?}");
        if let Some(a) = &hough {
            eprintln!("  hough score {}", quad_score(a, &smooth, w, h));
        }
        eprintln!("bright={bright:?}");
        if let Some(b) = &bright {
            eprintln!("  bright score {}", quad_score(b, &smooth, w, h));
        }
    }
    // Hough happily finds the cutting mat or the desk; the paper is brighter
    // than its surroundings, so a brightness score picks the sheet instead of
    // the largest frame in the picture.
    let quad = match (hough, bright) {
        (Some(a), Some(b)) => {
            if quad_score(&b, &smooth, w, h) >= quad_score(&a, &smooth, w, h) {
                b
            } else {
                a
            }
        }
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    let mut out = [0f32; 8];
    for (i, (x, y)) in quad.iter().enumerate() {
        out[i * 2] = (x / w as f32).clamp(0.0, 1.0);
        out[i * 2 + 1] = (y / h as f32).clamp(0.0, 1.0);
    }
    Some(out)
}

fn shrink(width: usize, height: usize, gray: &[u8], max_side: usize) -> (usize, usize, Vec<u8>) {
    let longest = width.max(height);
    if longest <= max_side {
        return (width, height, gray[..width * height].to_vec());
    }
    let k = longest as f32 / max_side as f32;
    let nw = ((width as f32 / k).round() as usize).max(1);
    let nh = ((height as f32 / k).round() as usize).max(1);
    let mut out = vec![0u8; nw * nh];
    for y in 0..nh {
        let sy = ((y as f32 * k) as usize).min(height - 1);
        for x in 0..nw {
            let sx = ((x as f32 * k) as usize).min(width - 1);
            out[y * nw + x] = gray[sy * width + sx];
        }
    }
    (nw, nh, out)
}

fn blur3(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0u32;
            let mut n = 0u32;
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let xx = x as i32 + dx;
                    let yy = y as i32 + dy;
                    if xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h {
                        sum += src[yy as usize * w + xx as usize] as u32;
                        n += 1;
                    }
                }
            }
            out[y * w + x] = (sum / n.max(1)) as u8;
        }
    }
    out
}

fn sobel(src: &[u8], w: usize, h: usize) -> Vec<u16> {
    let mut out = vec![0u16; w * h];
    if w < 3 || h < 3 {
        return out;
    }
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let p = |dx: i32, dy: i32| {
                src[(y as i32 + dy) as usize * w + (x as i32 + dx) as usize] as i32
            };
            let gx = -p(-1, -1) - 2 * p(-1, 0) - p(-1, 1) + p(1, -1) + 2 * p(1, 0) + p(1, 1);
            let gy = -p(-1, -1) - 2 * p(0, -1) - p(1, -1) + p(-1, 1) + 2 * p(0, 1) + p(1, 1);
            out[y * w + x] = (gx.abs() + gy.abs()).min(4095) as u16;
        }
    }
    out
}

/// Gradient pixels above an adaptive cut. The 93rd percentile keeps a textured
/// desk out; the minimum keeps a clean sheet on a plain table in.
fn edge_points(mag: &[u16], w: usize, h: usize) -> Vec<(i32, i32)> {
    let total = (w * h) as u32;
    let mut hist = [0u32; 256];
    for &m in mag {
        hist[(m as usize / 8).min(255)] += 1;
    }
    let mut acc = 0u32;
    let mut bin = 255usize;
    for (i, count) in hist.iter().enumerate() {
        acc += count;
        if acc as f32 >= total as f32 * 0.93 {
            bin = i;
            break;
        }
    }
    let mut cut = (bin * 8) as u16;
    if cut < 28 {
        cut = 28;
    }
    let mut points = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if mag[y * w + x] >= cut {
                points.push((x as i32, y as i32));
            }
        }
    }
    // A noisy frame can pass the percentile everywhere; take the strongest
    // eighth instead of feeding the Hough transform a solid block of pixels.
    if points.len() > w * h / 4 {
        let mut sorted: Vec<u16> = mag.to_vec();
        sorted.sort_unstable();
        let cut = sorted[(sorted.len() * 7 / 8).min(sorted.len() - 1)].max(28);
        points.clear();
        for y in 0..h {
            for x in 0..w {
                if mag[y * w + x] >= cut {
                    points.push((x as i32, y as i32));
                }
            }
        }
    }
    points
}

#[derive(Clone, Copy)]
struct Line {
    theta: usize,
    rho: f32,
    votes: u32,
}

fn hough_quad(edges: &[(i32, i32)], w: usize, h: usize) -> Option<[(f32, f32); 4]> {
    if edges.len() < 48 {
        return None;
    }
    let diag = ((w * w + h * h) as f32).sqrt().ceil() as i32 + 2;
    let rn = (2 * diag + 1) as usize;
    let mut acc = vec![0u32; 180 * rn];
    let mut cos = [0f32; 180];
    let mut sin = [0f32; 180];
    for (t, (c, s)) in cos.iter_mut().zip(sin.iter_mut()).enumerate() {
        let a = t as f32 * std::f32::consts::PI / 180.0;
        *c = a.cos();
        *s = a.sin();
    }
    for &(x, y) in edges {
        for t in 0..180 {
            let r = (x as f32 * cos[t] + y as f32 * sin[t]).round() as i32 + diag;
            if r >= 0 && (r as usize) < rn {
                acc[t * rn + r as usize] += 1;
            }
        }
    }
    let max_votes = acc.iter().copied().max().unwrap_or(0);
    if max_votes < 12 {
        return None;
    }
    let floor = (max_votes / 6).max(12);

    let mut lines: Vec<Line> = Vec::new();
    for t in 0..180usize {
        for r in 0..rn {
            let votes = acc[t * rn + r];
            if votes < floor {
                continue;
            }
            let mut local = true;
            'around: for dt in -2i32..=2 {
                let tt = (t as i32 + dt).rem_euclid(180) as usize;
                for dr in -3i32..=3 {
                    let rr = r as i32 + dr;
                    if rr < 0 || rr as usize >= rn {
                        continue;
                    }
                    if acc[tt * rn + rr as usize] > votes {
                        local = false;
                        break 'around;
                    }
                }
            }
            if local {
                lines.push(Line {
                    theta: t,
                    rho: (r as i32 - diag) as f32,
                    votes,
                });
            }
        }
    }
    lines.sort_by(|a, b| b.votes.cmp(&a.votes));
    // Keep one peak per side, not a cluster of neighbours.
    let mut kept: Vec<Line> = Vec::new();
    for line in lines {
        if kept.iter().any(|k| {
            angle_gap(k.theta, line.theta) <= 6 && (k.rho - line.rho).abs() <= 8.0
        }) {
            continue;
        }
        kept.push(line);
        if kept.len() >= 18 {
            break;
        }
    }
    if kept.len() < 4 {
        return None;
    }

    let frame_area = (w * h) as f32;
    let min_side = 0.10 * w.min(h) as f32;
    let mut best: Option<(f32, [(f32, f32); 4])> = None;
    for a in 0..kept.len() {
        for b in a + 1..kept.len() {
            if !parallel(kept[a], kept[b], 14) || rho_gap(kept[a], kept[b]) < min_side {
                continue;
            }
            for c in 0..kept.len() {
                if c == a || c == b {
                    continue;
                }
                for d in c + 1..kept.len() {
                    if d == a || d == b || !parallel(kept[c], kept[d], 14) {
                        continue;
                    }
                    if !perpendicular(kept[a], kept[c]) || rho_gap(kept[c], kept[d]) < min_side {
                        continue;
                    }
                    let Some(q) = intersect_quad(kept[a], kept[b], kept[c], kept[d], diag) else {
                        continue;
                    };
                    let Some(q) = check_quad(q, w, h, min_side) else {
                        continue;
                    };
                    let area = quad_area(&q);
                    if area < 0.12 * frame_area {
                        continue;
                    }
                    let votes = (kept[a].votes + kept[b].votes + kept[c].votes + kept[d].votes) as f32;
                    let score = votes + area / frame_area * 120.0;
                    if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                        best = Some((score, q));
                    }
                }
            }
        }
    }
    best.map(|(_, q)| q)
}

fn angle_gap(a: usize, b: usize) -> i32 {
    let d = (a as i32 - b as i32).abs();
    d.min(180 - d)
}

fn parallel(a: Line, b: Line, slack: i32) -> bool {
    angle_gap(a.theta, b.theta) <= slack
}

fn perpendicular(a: Line, b: Line) -> bool {
    (angle_gap(a.theta, b.theta) - 90).abs() <= 14
}

fn rho_gap(a: Line, b: Line) -> f32 {
    (a.rho - b.rho).abs()
}

fn intersect_quad(
    a: Line,
    b: Line,
    c: Line,
    d: Line,
    diag: i32,
) -> Option<[(f32, f32); 4]> {
    let cross = |p: Line, q: Line| -> Option<(f32, f32)> {
        let (c1, s1) = (
            (p.theta as f32 * std::f32::consts::PI / 180.0).cos(),
            (p.theta as f32 * std::f32::consts::PI / 180.0).sin(),
        );
        let (c2, s2) = (
            (q.theta as f32 * std::f32::consts::PI / 180.0).cos(),
            (q.theta as f32 * std::f32::consts::PI / 180.0).sin(),
        );
        let det = c1 * s2 - s1 * c2;
        if det.abs() < 1e-3 {
            return None;
        }
        let r1 = p.rho + diag as f32;
        let r2 = q.rho + diag as f32;
        Some(((r1 * s2 - r2 * s1) / det, (r2 * c1 - r1 * c2) / det))
    };
    let p0 = cross(a, c)?;
    let p1 = cross(a, d)?;
    let p2 = cross(b, d)?;
    let p3 = cross(b, c)?;
    Some(order_quad([p0, p1, p2, p3]))
}

/// Clockwise from the top-left-most corner, in image coordinates (y down).
fn order_quad(mut p: [(f32, f32); 4]) -> [(f32, f32); 4] {
    let cx = p.iter().map(|q| q.0).sum::<f32>() / 4.0;
    let cy = p.iter().map(|q| q.1).sum::<f32>() / 4.0;
    p.sort_by(|a, b| {
        let aa = (a.1 - cy).atan2(a.0 - cx);
        let bb = (b.1 - cy).atan2(b.0 - cx);
        aa.partial_cmp(&bb).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut start = 0;
    for (i, q) in p.iter().enumerate() {
        if q.0 + q.1 < p[start].0 + p[start].1 {
            start = i;
        }
    }
    let mut out = [(0.0, 0.0); 4];
    for i in 0..4 {
        out[i] = p[(i + start) % 4];
    }
    out
}

fn check_quad(q: [(f32, f32); 4], w: usize, h: usize, min_side: f32) -> Option<[(f32, f32); 4]> {
    let mx = 0.06 * w as f32;
    let my = 0.06 * h as f32;
    for (x, y) in q {
        if x < -mx || y < -my || x > w as f32 + mx || y > h as f32 + my {
            return None;
        }
    }
    let mut sign = 0.0f32;
    for i in 0..4 {
        let a = q[i];
        let b = q[(i + 1) % 4];
        let c = q[(i + 2) % 4];
        let cross = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
        if cross.abs() > 1.0 {
            if sign == 0.0 {
                sign = cross.signum();
            } else if cross.signum() != sign {
                return None;
            }
        }
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if len < min_side {
            return None;
        }
    }
    Some(q)
}

fn quad_area(q: &[(f32, f32); 4]) -> f32 {
    let mut sum = 0.0;
    for i in 0..4 {
        let a = q[i];
        let b = q[(i + 1) % 4];
        sum += a.0 * b.1 - b.0 * a.1;
    }
    sum.abs() * 0.5
}

fn point_in_quad(q: &[(f32, f32); 4], p: (f32, f32)) -> bool {
    let mut sign = 0.0f32;
    for i in 0..4 {
        let a = q[i];
        let b = q[(i + 1) % 4];
        let cross = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        if cross.abs() < 1e-3 {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if cross.signum() != sign {
            return false;
        }
    }
    true
}

/// How much a candidate looks like a sheet of paper: brighter inside than
/// outside, a sensible size, and not glued to every edge of the frame.
fn quad_score(q: &[(f32, f32); 4], gray: &[u8], w: usize, h: usize) -> f32 {
    let mut inside = 0u64;
    let mut inside_n = 0u64;
    let mut outside = 0u64;
    let mut outside_n = 0u64;
    let step = 3;
    let mut y = 0;
    while y < h {
        let mut x = 0;
        while x < w {
            let v = gray[y * w + x] as u64;
            if point_in_quad(q, (x as f32, y as f32)) {
                inside += v;
                inside_n += 1;
            } else {
                outside += v;
                outside_n += 1;
            }
            x += step;
        }
        y += step;
    }
    if inside_n == 0 || outside_n == 0 {
        return -1e9;
    }
    let inside_mean = inside as f32 / inside_n as f32;
    let outside_mean = outside as f32 / outside_n as f32;
    let contrast = (inside_mean - outside_mean).max(0.0);
    let area = quad_area(q) / (w * h) as f32;
    let mut margin = f32::MAX;
    for (x, y) in q {
        margin = margin.min(x.min(w as f32 - x).min(y.min(h as f32 - y)));
    }
    let margin = (margin.max(0.0) / w.min(h) as f32).min(1.0);
    contrast * 2.0 + area * 60.0 + margin * 20.0
}

/// A clean sheet on a plain table, when no four lines were trusted: the largest
/// bright region, with the four extreme points of its outline.
fn bright_quad(src: &[u8], w: usize, h: usize) -> Option<[(f32, f32); 4]> {
    let mut hist = [0u32; 256];
    for &v in src {
        hist[v as usize] += 1;
    }
    let total = (w * h) as u32;
    let mut sum = 0u64;
    for (v, count) in hist.iter().enumerate() {
        sum += v as u64 * *count as u64;
    }
    let mean = (sum / total as u64) as i32;
    let mut sum2 = 0u64;
    for (v, count) in hist.iter().enumerate() {
        let d = v as i32 - mean;
        sum2 += (d * d) as u64 * *count as u64;
    }
    let sigma = ((sum2 / total as u64) as f32).sqrt();
    if sigma < 8.0 {
        return None;
    }
    let cut = (mean as f32 + 0.25 * sigma).clamp(0.0, 255.0) as u8;

    let mut seen = vec![false; w * h];
    let mut best: Option<(f32, [(f32, f32); 4])> = None;
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..w * h {
        if seen[start] || src[start] < cut {
            continue;
        }
        let mut points = Vec::new();
        seen[start] = true;
        stack.push(start);
        while let Some(at) = stack.pop() {
            let x = at % w;
            let y = at / w;
            points.push((x as i32, y as i32));
            for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                let xx = x as i32 + dx;
                let yy = y as i32 + dy;
                if xx < 0 || yy < 0 || xx as usize >= w || yy as usize >= h {
                    continue;
                }
                let idx = yy as usize * w + xx as usize;
                if !seen[idx] && src[idx] >= cut {
                    seen[idx] = true;
                    stack.push(idx);
                }
            }
        }
        // A sheet may be small in the frame; it just has to be a real region.
        if points.len() < w * h / 25 || points.len() > w * h * 85 / 100 {
            continue;
        }
        // A region that touches every border is the background, not a sheet.
        let (mut l, mut r, mut t, mut b) = (false, false, false, false);
        for &(x, y) in &points {
            l |= x <= 1;
            r |= x as usize >= w - 2;
            t |= y <= 1;
            b |= y as usize >= h - 2;
        }
        if l && r && t && b {
            continue;
        }
        let count = points.len() as f32;
        let hull = convex_hull(points);
        if hull.len() < 4 {
            continue;
        }
        let pick = |score: &dyn Fn(&(f32, f32)) -> f32| -> (f32, f32) {
            *hull
                .iter()
                .max_by(|a, b| score(a).partial_cmp(&score(b)).unwrap())
                .unwrap()
        };
        let tl = *hull
            .iter()
            .min_by(|a, b| (a.0 + a.1).partial_cmp(&(b.0 + b.1)).unwrap())
            .unwrap();
        let br = pick(&|p| p.0 + p.1);
        let tr = pick(&|p| p.0 - p.1);
        let bl = pick(&|p| p.1 - p.0);
        let q = order_quad([tl, tr, br, bl]);
        let Some(q) = check_quad(q, w, h, 0.08 * w.min(h) as f32) else {
            continue;
        };
        let area = quad_area(&q);
        if area < 0.04 * (w * h) as f32 {
            continue;
        }
        // A page fills its own quad; a bright wall or a pile of papers does
        // not. That, plus brightness contrast, is what separates paper from
        // the desk it lies on.
        let fill = (count / area).min(1.5);
        let score = quad_score(&q, src, w, h) + fill * 80.0;
        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, q));
        }
    }
    best.map(|(_, q)| q)
}

fn convex_hull(mut points: Vec<(i32, i32)>) -> Vec<(f32, f32)> {
    points.sort_unstable();
    points.dedup();
    if points.len() < 3 {
        return Vec::new();
    }
    let cross = |o: (i32, i32), a: (i32, i32), b: (i32, i32)| {
        (a.0 - o.0) as i64 * (b.1 - o.1) as i64 - (a.1 - o.1) as i64 * (b.0 - o.0) as i64
    };
    let mut lower: Vec<(i32, i32)> = Vec::new();
    for &p in &points {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<(i32, i32)> = Vec::new();
    for &p in points.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
        .into_iter()
        .map(|(x, y)| (x as f32, y as f32))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(w: usize, h: usize, quad: &[(f32, f32); 4], sheet: u8, desk: u8) -> Vec<u8> {
        let mut img = vec![desk; w * h];
        for y in 0..h {
            for x in 0..w {
                if inside(quad, x as f32, y as f32) {
                    // A little unevenness, like a photographed sheet.
                    let shade = sheet.saturating_sub(((x + y) % 7) as u8);
                    img[y * w + x] = shade;
                }
            }
        }
        img
    }

    fn inside(q: &[(f32, f32); 4], x: f32, y: f32) -> bool {
        let mut sign = 0.0;
        for i in 0..4 {
            let a = q[i];
            let b = q[(i + 1) % 4];
            let cross = (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
            if cross.abs() < 1e-3 {
                continue;
            }
            if sign == 0.0 {
                sign = cross.signum();
            } else if cross.signum() != sign {
                return false;
            }
        }
        true
    }

    fn near(got: [f32; 8], want: &[(f32, f32); 4], w: usize, h: usize, px: f32) -> bool {
        for i in 0..4 {
            let gx = got[i * 2] * w as f32;
            let gy = got[i * 2 + 1] * h as f32;
            let dx = gx - want[i].0;
            let dy = gy - want[i].1;
            if (dx * dx + dy * dy).sqrt() > px {
                return false;
            }
        }
        true
    }

    #[test]
    fn finds_a_nearly_straight_sheet() {
        let (w, h) = (400, 300);
        let quad = [(40.0, 30.0), (360.0, 42.0), (350.0, 272.0), (50.0, 258.0)];
        let img = render(w, h, &quad, 238, 42);
        let got = detect_document(w as u32, h as u32, &img).expect("sheet not found");
        assert!(near(got, &quad, w, h, 14.0), "{got:?} vs {quad:?}");
    }

    #[test]
    fn finds_a_rotated_sheet() {
        let (w, h) = (420, 320);
        let (cx, cy) = (210.0, 160.0);
        let angle = 18.0f32.to_radians();
        let (s, c) = (angle.sin(), angle.cos());
        let rot = |x: f32, y: f32| (cx + x * c - y * s, cy + x * s + y * c);
        let quad = [
            rot(-150.0, -110.0),
            rot(150.0, -110.0),
            rot(150.0, 110.0),
            rot(-150.0, 110.0),
        ];
        let img = render(w, h, &quad, 232, 48);
        let got = detect_document(w as u32, h as u32, &img).expect("sheet not found");
        assert!(near(got, &quad, w, h, 16.0), "{got:?} vs {quad:?}");
    }

    #[test]
    fn finds_a_low_contrast_sheet() {
        let (w, h) = (400, 300);
        let quad = [(30.0, 24.0), (370.0, 30.0), (362.0, 276.0), (38.0, 268.0)];
        let img = render(w, h, &quad, 198, 156);
        let got = detect_document(w as u32, h as u32, &img).expect("sheet not found");
        assert!(near(got, &quad, w, h, 18.0), "{got:?} vs {quad:?}");
    }

    #[test]
    fn a_blank_frame_has_no_sheet() {
        let img = vec![128u8; 400 * 300];
        assert!(detect_document(400, 300, &img).is_none());
    }

    #[test]
    fn a_tiny_frame_is_refused() {
        let img = vec![200u8; 12 * 8];
        assert!(detect_document(12, 8, &img).is_none());
    }
}

#[cfg(test)]
mod file_probe {
    #[test]
    #[ignore = "reads DETECT_RAW, DETECT_W and DETECT_H"]
    fn reads_a_photo_from_the_environment() {
        let path = std::env::var("DETECT_RAW").expect("DETECT_RAW");
        let w: u32 = std::env::var("DETECT_W").expect("DETECT_W").parse().unwrap();
        let h: u32 = std::env::var("DETECT_H").expect("DETECT_H").parse().unwrap();
        let gray = std::fs::read(path).expect("raw file");
        println!("{:?}", super::detect_document(w, h, &gray));
    }
}
