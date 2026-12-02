use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, Transform};

#[derive(Clone, Debug)]
struct ParsedSvgPath {
    path: Path,
    fill_rule: FillRule,
}

/// Parses an SVG string and rasterizes its visible `<path>` geometry directly via `tiny-skia`
/// into an anti-aliased white straight-alpha GPU `Image` (`(255, 255, 255, alpha)`), ready to be
/// tinted dynamically for Dark or Light mode UI.
pub fn rasterize_svg_to_image(svg: &str, target_height_px: u32) -> (Image, f32) {
    let paths = parse_visible_svg_paths(svg);
    assert!(
        !paths.is_empty(),
        "SVG must contain at least one visible <path>"
    );

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for p in &paths {
        let b = p.path.bounds();
        min_x = min_x.min(b.left());
        min_y = min_y.min(b.top());
        max_x = max_x.max(b.right());
        max_y = max_y.max(b.bottom());
    }

    let vec_w = (max_x - min_x).max(1.0);
    let vec_h = (max_y - min_y).max(1.0);
    let aspect = vec_w / vec_h;

    let pad = 2_u32;
    let out_h = target_height_px.max(16);
    let inner_h = (out_h - pad * 2) as f32;
    let scale = inner_h / vec_h;
    let out_w = (vec_w * scale).ceil() as u32 + pad * 2;

    let mut pixmap = Pixmap::new(out_w, out_h).expect("valid SVG pixmap dimensions");
    let tx = Transform::from_translate(-min_x, -min_y)
        .post_scale(scale, scale)
        .post_translate(pad as f32, pad as f32);

    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;

    for p in &paths {
        pixmap.fill_path(&p.path, &paint, p.fill_rule, tx, None);
    }

    // Store straight white RGB with analytic AA alpha so egui tinting avoids dark/light halos.
    let mut rgba = pixmap.take();
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3];
        if a > 0 {
            px[0] = 255;
            px[1] = 255;
            px[2] = 255;
        } else {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        }
    }

    let mut image = Image::new(
        Extent3d {
            width: out_w,
            height: out_h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::linear();

    let rendered_aspect = out_w as f32 / out_h.max(1) as f32;
    let _ = aspect;
    (image, rendered_aspect)
}

fn parse_visible_svg_paths(svg: &str) -> Vec<ParsedSvgPath> {
    let mut out = Vec::new();
    let mut in_defs = 0_u32;
    let mut in_clip = 0_u32;
    let mut cursor = svg;

    while let Some(lt) = cursor.find('<') {
        let after_lt = &cursor[lt + 1..];
        let Some(gt) = after_lt.find('>') else {
            break;
        };
        let tag_body = after_lt[..gt].trim();
        cursor = &after_lt[gt + 1..];

        if tag_body.starts_with('?') || tag_body.starts_with('!') {
            continue;
        }

        let self_closing = tag_body.ends_with('/');
        let closing = tag_body.starts_with('/');
        let raw_name = tag_body
            .trim_start_matches('/')
            .trim_end_matches('/')
            .split(|c: char| c.is_whitespace())
            .next()
            .unwrap_or("");

        match raw_name {
            "defs" => {
                if closing {
                    in_defs = in_defs.saturating_sub(1);
                } else if !self_closing {
                    in_defs += 1;
                }
            }
            "clipPath" => {
                if closing {
                    in_clip = in_clip.saturating_sub(1);
                } else if !self_closing {
                    in_clip += 1;
                }
            }
            "path" if !closing && in_defs == 0 && in_clip == 0 => {
                let attrs = &tag_body[raw_name.len()..];
                if let Some(fill) = extract_attr(attrs, "fill")
                    && fill.eq_ignore_ascii_case("none")
                {
                    continue;
                }
                let Some(d) = extract_attr(attrs, "d") else {
                    continue;
                };
                let fill_rule = match extract_attr(attrs, "fill-rule").as_deref() {
                    Some(r) if r.eq_ignore_ascii_case("evenodd") => FillRule::EvenOdd,
                    _ => FillRule::Winding,
                };
                let transform = extract_attr(attrs, "transform")
                    .map(|t| parse_svg_transform(&t))
                    .unwrap_or_default();

                if let Some(raw_path) = parse_svg_path_data(&d)
                    && let Some(transformed) = raw_path.transform(transform)
                {
                    out.push(ParsedSvgPath {
                        path: transformed,
                        fill_rule,
                    });
                }
            }
            _ => {}
        }
    }

    out
}

fn extract_attr(attrs: &str, name: &str) -> Option<String> {
    let mut rest = attrs;
    while let Some(eq_idx) = rest.find('=') {
        let before = &rest[..eq_idx];
        let key = before
            .rsplit(|c: char| c.is_whitespace())
            .next()
            .unwrap_or("")
            .trim();

        let after_eq = rest[eq_idx + 1..].trim_start();
        let Some(quote) = after_eq.chars().next().filter(|&c| c == '"' || c == '\'') else {
            rest = after_eq;
            continue;
        };
        let val_start = &after_eq[quote.len_utf8()..];
        let Some(end_q) = val_start.find(quote) else {
            break;
        };
        if key == name {
            return Some(val_start[..end_q].to_owned());
        }
        rest = &val_start[end_q + quote.len_utf8()..];
    }
    None
}

fn parse_svg_transform(spec: &str) -> Transform {
    let mut result = Transform::identity();
    let mut s = spec.trim();

    while let Some(open) = s.find('(') {
        let Some(close) = s[open + 1..].find(')') else {
            break;
        };
        let op = s[..open].trim();
        let args = &s[open + 1..open + 1 + close];
        let nums = parse_number_list(args);

        let next = if op.eq_ignore_ascii_case("matrix") && nums.len() == 6 {
            Transform::from_row(nums[0], nums[1], nums[2], nums[3], nums[4], nums[5])
        } else if op.eq_ignore_ascii_case("translate") && !nums.is_empty() {
            Transform::from_translate(nums[0], nums.get(1).copied().unwrap_or(0.0))
        } else if op.eq_ignore_ascii_case("scale") && !nums.is_empty() {
            let sx = nums[0];
            let sy = nums.get(1).copied().unwrap_or(sx);
            Transform::from_scale(sx, sy)
        } else {
            Transform::identity()
        };

        result = result.pre_concat(next);
        s = s[open + 1 + close + 1..].trim_start();
    }

    result
}

fn parse_number_list(s: &str) -> Vec<f32> {
    let mut tok = PathTokenizer::new(s);
    let mut nums = Vec::new();
    while let Some(n) = tok.next_number() {
        nums.push(n);
    }
    nums
}

fn parse_svg_path_data(d: &str) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let mut tok = PathTokenizer::new(d);

    let mut cur = (0.0_f32, 0.0_f32);
    let mut start = (0.0_f32, 0.0_f32);
    let mut last_ctrl_c: Option<(f32, f32)> = None;
    let mut last_ctrl_q: Option<(f32, f32)> = None;
    let mut prev_cmd = '\0';

    while let Some(cmd) = tok.next_command(prev_cmd) {
        match cmd {
            'M' | 'm' => {
                let rel = cmd == 'm';
                let (Some(x), Some(y)) = (tok.next_number(), tok.next_number()) else {
                    break;
                };
                cur = if rel {
                    (cur.0 + x, cur.1 + y)
                } else {
                    (x, y)
                };
                start = cur;
                pb.move_to(cur.0, cur.1);
                prev_cmd = if rel { 'l' } else { 'L' };
                last_ctrl_c = None;
                last_ctrl_q = None;
            }
            'L' | 'l' => {
                let rel = cmd == 'l';
                let (Some(x), Some(y)) = (tok.next_number(), tok.next_number()) else {
                    break;
                };
                cur = if rel {
                    (cur.0 + x, cur.1 + y)
                } else {
                    (x, y)
                };
                pb.line_to(cur.0, cur.1);
                prev_cmd = cmd;
                last_ctrl_c = None;
                last_ctrl_q = None;
            }
            'H' | 'h' => {
                let rel = cmd == 'h';
                let Some(x) = tok.next_number() else {
                    break;
                };
                cur.0 = if rel { cur.0 + x } else { x };
                pb.line_to(cur.0, cur.1);
                prev_cmd = cmd;
                last_ctrl_c = None;
                last_ctrl_q = None;
            }
            'V' | 'v' => {
                let rel = cmd == 'v';
                let Some(y) = tok.next_number() else {
                    break;
                };
                cur.1 = if rel { cur.1 + y } else { y };
                pb.line_to(cur.0, cur.1);
                prev_cmd = cmd;
                last_ctrl_c = None;
                last_ctrl_q = None;
            }
            'C' | 'c' => {
                let rel = cmd == 'c';
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    tok.next_number(),
                    tok.next_number(),
                    tok.next_number(),
                    tok.next_number(),
                    tok.next_number(),
                    tok.next_number(),
                ) else {
                    break;
                };
                let (ax1, ay1, ax2, ay2, ax, ay) = if rel {
                    (
                        cur.0 + x1,
                        cur.1 + y1,
                        cur.0 + x2,
                        cur.1 + y2,
                        cur.0 + x,
                        cur.1 + y,
                    )
                } else {
                    (x1, y1, x2, y2, x, y)
                };
                pb.cubic_to(ax1, ay1, ax2, ay2, ax, ay);
                last_ctrl_c = Some((ax2, ay2));
                last_ctrl_q = None;
                cur = (ax, ay);
                prev_cmd = cmd;
            }
            'S' | 's' => {
                let rel = cmd == 's';
                let (Some(x2), Some(y2), Some(x), Some(y)) = (
                    tok.next_number(),
                    tok.next_number(),
                    tok.next_number(),
                    tok.next_number(),
                ) else {
                    break;
                };
                let (ax1, ay1) = match last_ctrl_c {
                    Some((cx, cy)) => (2.0 * cur.0 - cx, 2.0 * cur.1 - cy),
                    None => cur,
                };
                let (ax2, ay2, ax, ay) = if rel {
                    (cur.0 + x2, cur.1 + y2, cur.0 + x, cur.1 + y)
                } else {
                    (x2, y2, x, y)
                };
                pb.cubic_to(ax1, ay1, ax2, ay2, ax, ay);
                last_ctrl_c = Some((ax2, ay2));
                last_ctrl_q = None;
                cur = (ax, ay);
                prev_cmd = cmd;
            }
            'Q' | 'q' => {
                let rel = cmd == 'q';
                let (Some(x1), Some(y1), Some(x), Some(y)) = (
                    tok.next_number(),
                    tok.next_number(),
                    tok.next_number(),
                    tok.next_number(),
                ) else {
                    break;
                };
                let (ax1, ay1, ax, ay) = if rel {
                    (cur.0 + x1, cur.1 + y1, cur.0 + x, cur.1 + y)
                } else {
                    (x1, y1, x, y)
                };
                pb.quad_to(ax1, ay1, ax, ay);
                last_ctrl_q = Some((ax1, ay1));
                last_ctrl_c = None;
                cur = (ax, ay);
                prev_cmd = cmd;
            }
            'T' | 't' => {
                let rel = cmd == 't';
                let (Some(x), Some(y)) = (tok.next_number(), tok.next_number()) else {
                    break;
                };
                let (ax1, ay1) = match last_ctrl_q {
                    Some((qx, qy)) => (2.0 * cur.0 - qx, 2.0 * cur.1 - qy),
                    None => cur,
                };
                let (ax, ay) = if rel { (cur.0 + x, cur.1 + y) } else { (x, y) };
                pb.quad_to(ax1, ay1, ax, ay);
                last_ctrl_q = Some((ax1, ay1));
                last_ctrl_c = None;
                cur = (ax, ay);
                prev_cmd = cmd;
            }
            'Z' | 'z' => {
                pb.close();
                cur = start;
                prev_cmd = cmd;
                last_ctrl_c = None;
                last_ctrl_q = None;
            }
            _ => break,
        }
    }

    pb.finish()
}

struct PathTokenizer<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> PathTokenizer<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    fn skip_sep(&mut self) {
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_whitespace() || b == b',' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn next_command(&mut self, prev_cmd: char) -> Option<char> {
        self.skip_sep();
        if self.pos >= self.bytes.len() {
            return None;
        }
        let b = self.bytes[self.pos];
        if b.is_ascii_alphabetic() {
            self.pos += 1;
            Some(b as char)
        } else if prev_cmd != '\0' && prev_cmd != 'Z' && prev_cmd != 'z' {
            Some(prev_cmd)
        } else {
            None
        }
    }

    fn next_number(&mut self) -> Option<f32> {
        self.skip_sep();
        let start = self.pos;
        if self.pos >= self.bytes.len() {
            return None;
        }

        if matches!(self.bytes[self.pos], b'+' | b'-') {
            self.pos += 1;
        }

        let mut seen_dot = false;
        let mut seen_digit = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_digit() {
                seen_digit = true;
                self.pos += 1;
            } else if b == b'.' && !seen_dot {
                seen_dot = true;
                self.pos += 1;
            } else {
                break;
            }
        }

        if !seen_digit {
            self.pos = start;
            return None;
        }

        if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'e' | b'E') {
            let exp_save = self.pos;
            self.pos += 1;
            if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'+' | b'-') {
                self.pos += 1;
            }
            let mut exp_digits = false;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                exp_digits = true;
                self.pos += 1;
            }
            if !exp_digits {
                self.pos = exp_save;
            }
        }

        std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse::<f32>()
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOGO_SVG: &str = include_str!("../assets/logos/ShredderLogo.svg");
    const LOGO_TEXT_SVG: &str = include_str!("../assets/logos/ShredderLogoText.svg");

    #[test]
    fn rasterizes_logo_and_text_svgs_directly() {
        let (logo_img, logo_aspect) = rasterize_svg_to_image(LOGO_SVG, 160);
        let (text_img, text_aspect) = rasterize_svg_to_image(LOGO_TEXT_SVG, 120);

        assert!(logo_aspect > 1.3 && logo_aspect < 2.2);
        assert!(text_aspect > 5.0 && text_aspect < 8.5);

        let logo_data = logo_img.data.as_ref().expect("logo pixel data");
        let text_data = text_img.data.as_ref().expect("text pixel data");
        assert!(logo_data.chunks_exact(4).any(|px| px[3] > 200));
        assert!(text_data.chunks_exact(4).any(|px| px[3] > 200));
        // Confirm <defs> full-bleed clip rect was NOT rasterized into opaque corners
        assert_eq!(logo_data[3], 0);
        assert_eq!(text_data[3], 0);
    }
}
