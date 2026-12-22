//! Engine spine: HTML bytes → display list.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

use frihart_css::{MediaEnv, parse_stylesheet_media};
use frihart_gfx::DisplayOp;
use frihart_gfx::{DisplayList, from_boxes};
use frihart_html::{Block, author_css, document_title, parse, visible_fragments};
use frihart_layout::{FlowItem, LayoutBox, block_flow};
use frihart_style::{Align, Display, Element, contrast_on, list_marker, style_in};

/// JSON job for the sandboxed content worker (`frihart --content-worker`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutJob {
    pub html: String,
    pub extra_css: String,
    pub viewport_w: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutOut {
    pub title: String,
    pub display: DisplayList,
    pub sandboxed: bool,
    pub detail: String,
}

pub fn execute(job: &LayoutJob) -> LayoutOut {
    let frame = layout_html(&job.html, &job.extra_css, job.viewport_w);
    LayoutOut {
        title: frame.title,
        display: frame.display,
        sandboxed: false,
        detail: "in-process".into(),
    }
}

pub struct Frame {
    pub title: String,
    pub boxes: Vec<LayoutBox>,
    pub display: DisplayList,
    pub author_css: String,
}

pub fn layout_html(html: &str, extra_css: &str, viewport_w: f32) -> Frame {
    layout_html_ex(html, extra_css, viewport_w, (viewport_w * 0.75).max(480.0))
}

pub fn layout_html_ex(html: &str, extra_css: &str, viewport_w: f32, viewport_h: f32) -> Frame {
    let tree = parse(html);
    let author = author_css(&tree);
    // `@media` blocks are evaluated against the (letterboxed) viewport.
    let media = MediaEnv {
        width: viewport_w,
        height: viewport_h,
    };
    let user = parse_stylesheet_media(extra_css, media);
    let author_sheet = parse_stylesheet_media(&author, media);
    let body = style_in(
        &Element::tag("body"),
        &user,
        &author_sheet,
        viewport_w,
        viewport_h,
    );
    let content_w = body.width.unwrap_or(viewport_w).min(viewport_w).max(1.0);
    let mut items: Vec<FlowItem> = Vec::new();
    let mut field_i = 0usize;
    for frag in visible_fragments(&tree) {
        let el = element_from(&frag);
        let mut style = style_in(&el, &user, &author_sheet, content_w, viewport_h);
        style.color = contrast_on(body.background, style.color);
        let inline = matches!(frag.kind, Block::Inline(_) | Block::Link { .. });
        let (text, href, image, cells, field, rule) = match frag.kind {
            Block::Heading(_, t)
            | Block::Text(t)
            | Block::Inline(t)
            | Block::Quote(t)
            | Block::Caption(t)
            | Block::Pre(t) => (t, None, false, Vec::new(), None, false),
            Block::Link { text, href } => (text, Some(href), false, Vec::new(), None, false),
            Block::Rule => (String::new(), None, false, Vec::new(), None, true),
            Block::ListItem { index, text, .. } => {
                let prefix = list_marker(style.list_style, index);
                (
                    format!("{prefix}{text}"),
                    None,
                    false,
                    Vec::new(),
                    None,
                    false,
                )
            }
            Block::Image { alt, src } => {
                let label = if alt.is_empty() {
                    format!("[img {src}]")
                } else {
                    format!("[img] {alt}")
                };
                (label, None, true, Vec::new(), None, false)
            }
            Block::Field(f) => {
                let name = if f.label.is_empty() { f.name } else { f.label };
                let secret = f.input_type == "password";
                let slot = Some(frihart_layout::FieldSlot {
                    index: field_i,
                    secret,
                });
                field_i += 1;
                (name, None, false, Vec::new(), slot, false)
            }
            Block::TableRow { cells, header } => {
                if header {
                    style.font_weight = 700;
                }
                (String::new(), None, false, cells, None, false)
            }
        };
        // soft-wrap off for `pre` / `nowrap`; on for `normal` / `pre-wrap` / `pre-line`
        let preserve = style.white_space.no_wrap();
        if inline {
            style.display = Display::Inline;
        }
        items.push(FlowItem {
            text,
            style,
            href,
            preserve,
            image,
            rule,
            cells,
            field,
        });
    }
    let origin_y = body.margin;
    let mut boxes = block_flow(&items, content_w, origin_y);
    if matches!(body.text_align, Align::Center) {
        let dx = ((viewport_w - content_w) / 2.0).max(0.0);
        for b in &mut boxes {
            b.x += dx;
        }
    }
    let mut display = from_boxes(&boxes);
    if body.background != 0 {
        let h = boxes
            .iter()
            .map(|b| b.y + b.h)
            .fold(viewport_h, f32::max)
            .max(1.0);
        display.ops.insert(
            0,
            DisplayOp::Fill {
                x: 0.0,
                y: 0.0,
                w: viewport_w,
                h,
                color: body.background,
            },
        );
    }
    Frame {
        title: document_title(&tree),
        boxes,
        display,
        author_css: author,
    }
}

fn element_from(frag: &frihart_html::Fragment) -> Element {
    Element {
        tag: frag.qual.tag.clone(),
        id: frag.qual.id.clone(),
        classes: frag.qual.classes.clone(),
        attrs: frag.qual.attrs.clone(),
        preceding: preceding_of(&frag.qual),
        place: place_of(frag.qual.sibling_stats()),
        ancestors: frag
            .ancestors
            .iter()
            .map(|q| Element {
                tag: q.tag.clone(),
                id: q.id.clone(),
                classes: q.classes.clone(),
                attrs: q.attrs.clone(),
                preceding: preceding_of(q),
                place: place_of(q.sibling_stats()),
                ancestors: Vec::new(),
            })
            .collect(),
    }
}

fn place_of(stats: Option<frihart_html::SiblingStats>) -> Option<frihart_style::SiblingPlace> {
    stats.map(|s| frihart_style::SiblingPlace {
        index: s.index,
        count: s.count,
        of_type_index: s.of_type_index,
        of_type_count: s.of_type_count,
    })
}

fn preceding_of(qual: &frihart_html::Qual) -> Vec<Element> {
    if !qual.on_sibling_axis() {
        return Vec::new();
    }
    let shown = qual.preceding_siblings();
    let end = qual.sibling_index().min(qual.sibling_count());
    let start = end.saturating_sub(shown.len());
    shown
        .iter()
        .enumerate()
        .map(|(offset, s)| Element {
            tag: s.tag.clone(),
            id: s.id.clone(),
            classes: s.classes.clone(),
            attrs: s.attrs.clone(),
            ancestors: Vec::new(),
            preceding: Vec::new(),
            place: place_of(qual.sibling_stats_at(start + offset)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use frihart_style::FontSlot;

    #[test]
    fn lays_out_heading() {
        let f = layout_html("<title>T</title><h1>Hi</h1><p>there</p>", "", 640.0);
        assert_eq!(f.title, "T");
        assert!(f.boxes.len() >= 2);
        assert!(!f.display.ops.is_empty());
    }

    #[test]
    fn attribute_selectors_reach_the_painted_boxes() {
        let html = r#"<style>
            div[lang|="en"] a[rel~="me"] { color: #112233 }
            a[href^="http://"] { color: #abcdef }
          </style>
          <div lang="en-GB"><p>
            <a rel="me nofollow" href="https://example.com/a">secure</a>
            <a href="http://example.com/b">plain</a>
            <a href="mailto:a@example.com">mail</a>
          </p></div>"#;
        let f = layout_html(html, "", 400.0);
        let color = |href: &str| {
            f.boxes
                .iter()
                .find(|b| b.href.as_deref() == Some(href))
                .unwrap_or_else(|| panic!("missing {href}"))
                .style
                .color
        };
        assert_eq!(color("https://example.com/a"), 0x00112233);
        assert_eq!(color("http://example.com/b"), 0x00abcdef);
        assert_eq!(color("mailto:a@example.com"), 0x00F5C400);
    }

    #[test]
    fn sibling_combinators_reach_the_painted_boxes() {
        let html = r#"<style>
            h1 + p { color: #112233 }
            dt + dd { color: #445566 }
            h1 ~ .later { color: #778899 }
          </style>
          <h1>Title</h1>
          <p>next</p>
          <script></script>
          <p class="later">after</p>
          <dl><dt>term</dt><dd>def</dd></dl>"#;
        let f = layout_html(html, "", 400.0);
        let color = |text: &str| {
            f.boxes
                .iter()
                .find(|b| b.text.contains(text))
                .unwrap_or_else(|| panic!("missing {text}"))
                .style
                .color
        };
        assert_eq!(color("next"), 0x00112233, "adjacent sibling");
        assert_eq!(color("after"), 0x00778899, "general sibling across script");
        assert_ne!(color("after"), 0x00112233, "script breaks +");
        assert_eq!(color("def"), 0x00445566, "dt + dd");
        assert_ne!(color("term"), 0x00445566);
    }

    #[test]
    fn structural_pseudos_reach_the_painted_boxes() {
        let html = r#"<style>
            ul > li:nth-child(odd) { color: #112233 }
            ul > li:nth-child(even) { color: #445566 }
            ul > li:first-child { background-color: #111111 }
            ul > li:last-child { font-weight: 700 }
            h2:first-of-type { color: #778899 }
            h2:nth-last-of-type(1) { color: #aabbcc }
            p:only-child { color: #010203 }
            strong.note:not(.skip) { color: #0a0b0c }
            p:nth-child(2) { background-color: #0d0e0f }
          </style>
          <div>
            <h2>one</h2>
            <p>mid</p>
            <h2>two</h2>
            <ul>
              <li>alpha</li>
              <li>beta</li>
              <li>gamma</li>
            </ul>
          </div>
          <section><p>alone</p></section>
          <p><strong class="note">kept</strong> <strong class="note skip">dropped</strong></p>"#;
        let f = layout_html(html, "", 400.0);
        let box_of = |text: &str| {
            f.boxes
                .iter()
                .find(|b| b.text.contains(text))
                .unwrap_or_else(|| panic!("missing {text}"))
        };
        assert_eq!(box_of("alpha").style.color, 0x00112233);
        assert_eq!(box_of("alpha").style.background, 0x00111111);
        assert_eq!(box_of("beta").style.color, 0x00445566);
        assert_eq!(
            box_of("gamma").style.color,
            0x00112233,
            "third child is odd"
        );
        assert_eq!(box_of("gamma").style.background, 0, "not the first child");
        assert_eq!(box_of("gamma").style.font_weight, 700);
        assert_ne!(box_of("alpha").style.font_weight, 700);
        assert_eq!(box_of("one").style.color, 0x00778899);
        assert_eq!(box_of("two").style.color, 0x00aabbcc);
        assert_eq!(box_of("alone").style.color, 0x00010203);
        assert_eq!(box_of("kept").style.color, 0x000a0b0c);
        assert_ne!(box_of("dropped").style.color, 0x000a0b0c);
        // Inside the div, the first h2 is child 1 and this paragraph is child 2.
        assert_eq!(box_of("mid").style.background, 0x000d0e0f);
        assert_eq!(box_of("alone").style.background, 0);
    }

    #[test]
    fn style_tag_changes_size() {
        let f = layout_html(
            "<style>h1{font-size:10px}</style><title>T</title><h1>Hi</h1>",
            "",
            400.0,
        );
        assert!(f.author_css.contains("font-size"));
        assert_eq!(f.boxes[0].style.font_size, 10.0);
    }

    #[test]
    fn font_family_uses_engine_slots() {
        let html =
            r#"<style>p{font-family:"Comic Sans MS", monospace}</style><p>codey</p><pre>raw</pre>"#;
        let f = layout_html(html, "", 400.0);
        let p = f
            .boxes
            .iter()
            .find(|b| b.text.contains("codey"))
            .expect("p");
        assert_eq!(p.style.font_family, FontSlot::Mono);
        let pre = f
            .boxes
            .iter()
            .find(|b| b.text.contains("raw"))
            .expect("pre");
        assert_eq!(pre.style.font_family, FontSlot::Mono);
    }

    #[test]
    fn user_css_then_author() {
        let html = r#"<article id="main"><p class="lead">Hello there this is a paragraph.</p>
            <a href="https://ex.test/x">link</a>
            <ul><li>item</li></ul>
            <style>.lead { font-size: 18px }</style></article>"#;
        let f = layout_html(html, "p { max-width: 320px; line-height: 1.6 }", 640.0);
        let p = f
            .boxes
            .iter()
            .find(|b| b.text.contains("Hello"))
            .expect("p");
        assert_eq!(p.style.font_size, 18.0);
        assert_eq!(p.style.max_width, Some(320.0));
        assert!(
            f.display
                .hit_test(
                    4.0,
                    f.boxes
                        .iter()
                        .find(|b| b.href.is_some())
                        .map(|b| b.y + 2.0)
                        .unwrap_or(0.0)
                )
                .is_some()
                || f.boxes
                    .iter()
                    .any(|b| b.href.as_deref() == Some("https://ex.test/x"))
        );
        assert!(f.boxes.iter().any(|b| b.text.starts_with('•')));
    }

    #[test]
    fn tables_become_columns() {
        let f = layout_html(
            "<table><tr><td>left</td><td>right</td></tr><tr><td>1</td><td>2</td></tr></table>",
            "",
            400.0,
        );
        let left = f.boxes.iter().find(|b| b.text == "left").expect("left");
        let right = f.boxes.iter().find(|b| b.text == "right").expect("right");
        let one = f.boxes.iter().find(|b| b.text == "1").expect("1");
        assert!(right.x > left.x);
        assert!((left.y - right.y).abs() < 0.5);
        assert!(one.y > left.y);
        assert!((one.x - left.x).abs() < 0.5);
        assert!(left.cell && right.cell);
    }

    #[test]
    fn fields_are_display_ops() {
        let f = layout_html(
            r#"<form><input name="email" type="email" placeholder="mail"></form>"#,
            "",
            400.0,
        );
        assert!(
            f.display
                .ops
                .iter()
                .any(|op| matches!(op, frihart_gfx::DisplayOp::Field { index: 0, .. }))
        );
    }

    #[test]
    fn hr_is_a_rule_fill() {
        let f = layout_html("<p>a</p><hr><p>b</p>", "", 400.0);
        assert!(f.boxes.iter().any(|b| b.rule));
        assert!(f.display.ops.iter().any(|op| matches!(
            op,
            frihart_gfx::DisplayOp::Fill { h, .. } if *h <= 4.0
        )));
    }

    #[test]
    fn caption_is_text() {
        let f = layout_html(
            "<table><caption>Nums</caption><tr><td>1</td></tr></table>",
            "",
            400.0,
        );
        assert!(f.boxes.iter().any(|b| b.text == "Nums"));
    }

    #[test]
    fn em_weight_and_border() {
        let f = layout_html(
            "<style>p{font-size:2em;font-weight:700;border:2px solid #445566}</style><p>Hi</p>",
            "",
            400.0,
        );
        let p = f.boxes.iter().find(|b| b.text == "Hi").expect("p");
        assert_eq!(p.style.font_size, 32.0);
        assert_eq!(p.style.font_weight, 700);
        assert_eq!(p.style.border_width, 2.0);
        assert!(
            f.display
                .ops
                .iter()
                .any(|op| matches!(op, frihart_gfx::DisplayOp::Text { weight: 700, .. }))
        );
    }

    #[test]
    fn job_roundtrip_json() {
        let job = LayoutJob {
            html: "<h1>Hi</h1>".into(),
            extra_css: String::new(),
            viewport_w: 400.0,
        };
        let raw = serde_json::to_string(&job).unwrap();
        let back: LayoutJob = serde_json::from_str(&raw).unwrap();
        let out = execute(&back);
        assert!(!out.display.is_empty());
        assert!(out.display.find("Hi").is_some());
    }

    #[test]
    fn strong_paints_bold_on_the_same_line() {
        let f = layout_html("<p>hello <strong>bold</strong> world</p>", "", 400.0);
        let bold = f.boxes.iter().find(|b| b.text == "bold").expect("bold");
        assert_eq!(bold.style.font_weight, 700);
        assert!(f.boxes.iter().any(|b| b.text.contains("hello")));
        assert!(f.boxes.iter().any(|b| b.text.contains("world")));
        let hello = f
            .boxes
            .iter()
            .find(|b| b.text.contains("hello"))
            .expect("hello");
        assert!((hello.y - bold.y).abs() < 1.0);
        assert!(bold.x > hello.x);
    }

    const EXAMPLE_COM: &str = r#"<!doctype html><html lang="en"><head><title>Example Domain</title><link rel="icon" href="data:,"><meta name="viewport" content="width=device-width, initial-scale=1"><style>body{background:#eee;width:60vw;margin:15vh auto;font-family:system-ui,sans-serif}h1{font-size:1.5em}div{opacity:0.8}a:link,a:visited{color:#348}</style></head><body><div><h1>Example Domain</h1><p>This domain is for use in documentation examples without needing permission. Avoid use in operations.</p><p><a href="https://iana.org/domains/example">Learn more</a></p></div></body></html>"#;

    #[test]
    fn example_com_is_readable() {
        let f = layout_html_ex(EXAMPLE_COM, "", 1000.0, 800.0);
        assert_eq!(f.title, "Example Domain");
        let h1 = f
            .boxes
            .iter()
            .find(|b| b.text == "Example Domain")
            .expect("h1");
        assert!((h1.style.font_size - 24.0).abs() < 0.5);
        assert!(
            f.boxes
                .iter()
                .any(|b| b.text.contains("documentation examples"))
        );
        let link = f
            .boxes
            .iter()
            .find(|b| b.href.as_deref() == Some("https://iana.org/domains/example"))
            .expect("iana");
        assert_eq!(link.text, "Learn more");
        assert_eq!(link.style.color, 0x00334488);
        assert!(h1.x > 50.0);
        assert!(h1.style.color < 0x00800000);
        assert!(f.display.ops.iter().any(|op| matches!(
            op,
            DisplayOp::Fill {
                color: 0x00eeeeee,
                ..
            }
        )));
    }

    #[test]
    fn rfc1918_is_readable() {
        let html = include_str!("../testdata/rfc1918.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert_eq!(f.title, "Address Allocation for Private Internets");
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("10.0.0.0"));
        assert!(blob.contains("172.16"));
        assert!(blob.contains("192.168"));
        assert!(blob.contains("private"));
        assert!(f.boxes.iter().any(|b| b.preserve));
        assert!(f.boxes.iter().any(|b| b.rule));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert_eq!(wide.title, f.title);
        assert!(wide.boxes.iter().any(|b| b.text.contains("10.0.0.0")));
    }

    #[test]
    fn suckless_is_readable() {
        let html = include_str!("../testdata/suckless.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.to_ascii_lowercase().contains("suckless"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("dwm") || f.boxes.iter().any(|b| b.text.contains("dwm")));
        assert!(f.boxes.iter().any(|b| b.text.contains("News")));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("dwm.suckless.org"))
        }));
        assert!(
            f.boxes
                .iter()
                .any(|b| b.href.as_deref() == Some("https://dwm.suckless.org/")
                    || b.href.as_deref() == Some("https://dwm.suckless.org"))
        );
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(wide.title.to_ascii_lowercase().contains("suckless"));
    }

    #[test]
    fn gnu_philosophy_is_readable() {
        let html = include_str!("../testdata/gnu-philosophy.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("Philosophy of the GNU Project"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("Free software") || blob.contains("free software"));
        assert!(blob.contains("four essential freedoms"));
        assert!(f.boxes.iter().any(|b| b.text.contains("Introduction")));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("/philosophy/free-sw.html"))
        }));
        assert!(
            blob.contains('—') || blob.contains("copied and changed"),
            "mdash or surrounding sentence"
        );
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(wide.title.contains("Philosophy of the GNU Project"));
        assert!(wide.boxes.iter().any(|b| b.text.contains("Free Software")));
    }

    #[test]
    fn kernel_org_is_readable() {
        let html = include_str!("../testdata/kernel.org.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("Linux Kernel Archives"));
        assert!(
            f.boxes
                .iter()
                .any(|b| b.text.contains("Linux Kernel Archives"))
        );
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("mainline"));
        assert!(blob.contains("stable"));
        assert!(blob.contains("7.2"));
        assert!(f.boxes.iter().any(|b| b.cell && b.text.contains("7.2")));
        assert!(
            blob.contains("git.kernel.org")
                || f.boxes.iter().any(|b| b.text.contains("git.kernel.org"))
        );
        assert!(f.boxes.iter().any(|b| b.href.as_deref().is_some_and(|h| {
            h.contains("kernel.org") && (h.contains("about") || h.contains("releases"))
        })));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(wide.title.contains("Linux Kernel Archives"));
        assert!(
            wide.boxes
                .iter()
                .any(|b| b.cell && b.text.contains("mainline"))
        );
    }

    #[test]
    fn docs_kernel_org_is_readable() {
        let html = include_str!("../testdata/docs.kernel.org.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("Linux Kernel documentation"));
        assert!(
            f.boxes
                .iter()
                .any(|b| matches!(b.text.as_str(), t if t.contains("Linux Kernel documentation") && !t.contains('¶')))
        );
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("work in progress") || blob.contains("development community"));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("process/development-process.html"))
        }));
        assert!(
            f.boxes
                .iter()
                .any(|b| b.text.contains("Submitting patches"))
        );
        assert!(!f.boxes.iter().any(|b| b.text.contains("Quick search")));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(wide.title.contains("Linux Kernel documentation"));
    }

    #[test]
    fn ietf_org_is_readable() {
        let html = include_str!("../testdata/ietf.org.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("IETF"));
        assert!(f.title.contains("Internet Engineering Task Force"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("Welcome to the IETF") || blob.contains("IETF 126"));
        assert!(blob.contains("San Francisco"));
        assert!(
            blob.contains("standards")
                || blob.contains("Internet standards")
                || blob.contains("open standards")
        );
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("/meeting/127") || h.contains("/live/") || h.contains("/meeting/")
            })
        }));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(wide.title.contains("IETF"));
    }

    #[test]
    fn rfc_editor_org_is_readable() {
        let html = include_str!("../testdata/rfc-editor.org.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("RFC Editor"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("official home of RFCs") || blob.contains("The official home"));
        assert!(blob.contains("Latest RFCs") || blob.contains("What Is an RFC"));
        assert!(blob.contains("RFC 10030") || blob.contains("RFC 10031"));
        assert!(blob.contains("Network Time Protocol") || blob.contains("Latest RFCs"));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("/info/rfc10030"))
                && (b.text.contains("RFC 10030") || b.text.contains("Network Time Protocol"))
        }));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(wide.title.contains("RFC Editor"));
    }

    #[test]
    fn w3_org_is_readable() {
        let html = include_str!("../testdata/w3.org.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("W3C"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("Making the web work"));
        assert!(blob.contains("World Wide Web Consortium"));
        assert!(blob.contains("TPAC 2026") || blob.contains("Web standards"));
        assert!(blob.contains("ARIA in HTML") || blob.contains("standards and guidelines"));
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| h.contains("/standards"))
                && b.text.contains("standards")
        }));
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| h.contains("/news/")) && b.text.contains("ARIA")
        }));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(wide.title.contains("W3C"));
        assert!(
            wide.boxes
                .iter()
                .any(|b| b.text.contains("Making the web work"))
        );
    }

    #[test]
    fn w3_org_tr_index_is_readable() {
        let html = include_str!("../testdata/w3.org-tr.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("W3C standards and drafts"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("W3C publishes a range of technical reports"));
        assert!(blob.contains("1236"));
        assert!(blob.contains("families"));
        assert!(blob.contains("RDF 1.2 Turtle"));
        assert!(blob.contains("Draft Standard") || blob.contains("Recommendation"));
        assert!(
            f.boxes
                .iter()
                .any(|b| b.text.contains("RDF") && !b.text.contains("Turtle"))
        );
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("/TR/rdf12-turtle/"))
                && b.text.contains("RDF 1.2 Turtle")
        }));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("/TR/WCAG22/") || h.contains("/TR/wcag-3.0/"))
                || b.text.contains("WCAG")
        }));
        assert!(blob.contains("Tags"));
        assert!(blob.contains("Deliverers"));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(wide.title.contains("W3C standards and drafts"));
        assert!(wide.boxes.iter().any(|b| b.text.contains("RDF 1.2 Turtle")));
    }

    #[test]
    fn webarch_is_readable() {
        let html = include_str!("../testdata/webarch.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("Architecture of the World Wide Web"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("W3C Recommendation") || blob.contains("15 December 2004"));
        assert!(blob.contains("identification of resources"));
        assert!(blob.contains("Identification"));
        assert!(blob.contains("Interaction"));
        assert!(blob.contains("Data Formats"));
        assert!(blob.contains("Orthogonal") || blob.contains("orthogonal"));
        assert!(blob.contains("URI"));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("/TR/webarch") || h.contains("REC-webarch"))
        }));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("#intro") || h.contains("#identification"))
        }));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(wide.title.contains("Architecture of the World Wide Web"));
        assert!(wide.boxes.iter().any(|b| b.text.contains("Identification")));
    }

    #[test]
    fn rfc9110_is_readable() {
        let html = include_str!("../testdata/rfc9110.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("RFC 9110"));
        assert!(f.title.contains("HTTP Semantics"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("HTTP Semantics"));
        assert!(blob.contains("Abstract"));
        assert!(blob.contains("Status of This Memo") || blob.contains("Standards Track"));
        assert!(blob.contains("Methods") || blob.contains("GET"));
        assert!(blob.contains("idempotent") || blob.contains("safe"));
        assert!(
            f.boxes
                .iter()
                .any(|b| b.preserve && (b.text.contains("HTTP") || b.text.contains("=")))
        );
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("rfc-editor.org") || h.contains("/rfc/rfc"))
        }));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(wide.title.contains("HTTP Semantics"));
        assert!(wide.boxes.iter().any(|b| b.text.contains("Abstract")));
    }

    #[test]
    fn wcag22_is_readable() {
        let html = include_str!("../testdata/wcag22.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("WCAG 2.2") || f.title.contains("Web Content Accessibility"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("Web Content Accessibility Guidelines"));
        assert!(blob.contains("Abstract"));
        assert!(blob.contains("Perceivable"));
        assert!(blob.contains("Operable"));
        assert!(blob.contains("Understandable") || blob.contains("Robust"));
        assert!(blob.contains("Guideline 1.1") || blob.contains("Text Alternatives"));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("/TR/WCAG22") || h.contains("REC-WCAG22"))
        }));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(wide.title.contains("WCAG") || wide.title.contains("Accessibility"));
        assert!(wide.boxes.iter().any(|b| b.text.contains("Perceivable")));
    }

    #[test]
    fn rfc8446_is_readable() {
        let html = include_str!("../testdata/rfc8446.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("Transport Layer Security") || f.title.contains("TLS"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("TLS") && blob.contains("1.3"));
        assert!(blob.contains("Abstract"));
        assert!(blob.contains("Handshake") || blob.contains("ClientHello"));
        assert!(f.boxes.iter().any(|b| b.preserve));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(wide.title.contains("TLS") || wide.title.contains("Transport Layer Security"));
    }

    #[test]
    fn rfc5280_is_readable() {
        let html = include_str!("../testdata/rfc5280.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(
            f.title.contains("X.509")
                || f.title.contains("Public Key Infrastructure")
                || f.title.contains("Certificate")
        );
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("X.509"));
        assert!(blob.contains("Abstract"));
        assert!(blob.contains("Certificate") || blob.contains("CRL"));
        assert!(f.boxes.iter().any(|b| b.preserve));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(
            wide.title.contains("X.509")
                || wide.title.contains("Certificate")
                || wide.title.contains("Public Key")
        );
    }

    #[test]
    fn rfc8032_is_readable() {
        let html = include_str!("../testdata/rfc8032.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(
            f.title.contains("EdDSA")
                || f.title.contains("Edwards-Curve")
                || f.title.contains("Ed25519")
        );
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("EdDSA") || blob.contains("Ed25519"));
        assert!(blob.contains("Abstract"));
        assert!(blob.contains("edwards25519") || blob.contains("Ed25519"));
        assert!(f.boxes.iter().any(|b| b.preserve));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(
            wide.title.contains("EdDSA")
                || wide.title.contains("Edwards-Curve")
                || wide.title.contains("Ed25519")
        );
    }

    #[test]
    fn rfc7748_is_readable() {
        let html = include_str!("../testdata/rfc7748.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(
            f.title.contains("Elliptic Curves")
                || f.title.contains("Curve25519")
                || f.title.contains("X25519")
        );
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("Curve25519") || blob.contains("X25519"));
        assert!(blob.contains("Abstract"));
        assert!(blob.contains("Elliptic") || blob.contains("X25519"));
        assert!(f.boxes.iter().any(|b| b.preserve));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(
            wide.title.contains("Elliptic Curves")
                || wide.title.contains("Curve25519")
                || wide.title.contains("X25519")
        );
    }

    #[test]
    fn openbsd_org_is_readable() {
        let html = include_str!("../testdata/openbsd.org.html");
        let f = layout_html_ex(html, "https://www.openbsd.org/", 1000.0, 800.0);
        assert!(f.title.contains("OpenBSD"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("About OpenBSD") || blob.contains("Project Goals"));
        assert!(blob.contains("FREE"));
        assert!(blob.contains("OpenSSH"));
        assert!(blob.contains("remote holes") || blob.contains("OpenBSD 7.9"));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("security.html") || h.contains("openssh.com"))
        }));
        let wide = layout_html_ex(html, "https://www.openbsd.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("OpenBSD"));
    }

    #[test]
    fn openssh_com_is_readable() {
        let html = include_str!("../testdata/openssh.com.html");
        let f = layout_html_ex(html, "https://www.openssh.org/", 1000.0, 800.0);
        assert!(f.title.contains("OpenSSH"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("About OpenSSH") || blob.contains("Project Goals"));
        assert!(blob.contains("OpenSSH 10.5") || blob.contains("premier connectivity"));
        assert!(blob.contains("ssh") || blob.contains("SSH protocol"));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("security.html") || h.contains("releasenotes.html"))
        }));
        let wide = layout_html_ex(html, "https://www.openssh.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("OpenSSH"));
    }

    #[test]
    fn libressl_org_is_readable() {
        let html = include_str!("../testdata/libressl.org.html");
        let f = layout_html_ex(html, "https://www.libressl.org/", 1000.0, 800.0);
        assert!(f.title.contains("LibreSSL"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("About LibreSSL") || blob.contains("Project Goals"));
        assert!(blob.contains("LibreSSL 4.3.2") || blob.contains("forked from"));
        assert!(blob.contains("libcrypto") || blob.contains("libtls"));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("goals.html") || h.contains("releases.html"))
        }));
        let wide = layout_html_ex(html, "https://www.libressl.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("LibreSSL"));
    }

    #[test]
    fn openbsdfoundation_org_is_readable() {
        let html = include_str!("../testdata/openbsdfoundation.org.html");
        let f = layout_html_ex(html, "https://www.openbsdfoundation.org/", 1000.0, 800.0);
        assert!(f.title.contains("OpenBSD Foundation"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("OpenBSD Foundation") || blob.contains("Funding for OpenBSD"));
        assert!(blob.contains("Donations") || blob.contains("Bylaws"));
        assert!(blob.contains("2026 Fundraising") || blob.contains("not-for-profit"));
        assert!(blob.contains("OpenSSH") || blob.contains("LibreSSL"));
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("donations.html")
                    || h.contains("campaign2026.html")
                    || h.contains("bylaws.html")
            })
        }));
        let wide = layout_html_ex(html, "https://www.openbsdfoundation.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("OpenBSD Foundation"));
    }

    #[test]
    fn openbgpd_org_is_readable() {
        let html = include_str!("../testdata/openbgpd.org.html");
        let f = layout_html_ex(html, "https://www.openbgpd.org/", 1000.0, 800.0);
        assert!(f.title.contains("OpenBGPD"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("About OpenBGPD") || blob.contains("Project Goals"));
        assert!(blob.contains("Border Gateway Protocol") || blob.contains("FREE"));
        assert!(blob.contains("Manual Pages") || blob.contains("Presentations"));
        assert!(blob.contains("BGP") || blob.contains("OpenBSD"));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("goals.html") || h.contains("manual.html"))
        }));
        let wide = layout_html_ex(html, "https://www.openbgpd.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("OpenBGPD"));
    }

    #[test]
    fn opensmtpd_org_is_readable() {
        let html = include_str!("../testdata/opensmtpd.org.html");
        let f = layout_html_ex(html, "https://www.opensmtpd.org/", 1000.0, 800.0);
        assert!(f.title.contains("OpenSMTPD"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("About OpenSMTPD") || blob.contains("Project Goals"));
        assert!(blob.contains("FREE") || blob.contains("SMTP"));
        assert!(blob.contains("Manual Pages") || blob.contains("Presentations"));
        assert!(blob.contains("RFC 5321") || blob.contains("OpenBSD"));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("goals.html") || h.contains("manual.html"))
        }));
        let wide = layout_html_ex(html, "https://www.opensmtpd.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("OpenSMTPD"));
    }

    #[test]
    fn openntpd_org_is_readable() {
        let html = include_str!("../testdata/openntpd.org.html");
        let f = layout_html_ex(html, "https://www.openntpd.org/", 1000.0, 800.0);
        assert!(f.title.contains("OpenNTPD"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("About OpenNTPD") || blob.contains("Project Goals"));
        assert!(blob.contains("FREE") || blob.contains("Network Time Protocol"));
        assert!(blob.contains("Manual Pages") || blob.contains("Presentations"));
        assert!(blob.contains("NTP") || blob.contains("OpenBSD"));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("goals.html") || h.contains("manual.html"))
        }));
        let wide = layout_html_ex(html, "https://www.openntpd.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("OpenNTPD"));
    }

    #[test]
    fn wireguard_com_is_readable() {
        let html = include_str!("../testdata/wireguard.com.html");
        let f = layout_html_ex(html, "https://www.wireguard.com/", 1000.0, 800.0);
        assert!(f.title.contains("WireGuard"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("Installation") || blob.contains("Quick Start"));
        assert!(
            blob.contains("VPN") || blob.contains("cryptography") || blob.contains("Cryptokey")
        );
        assert!(
            blob.contains("Protocol")
                || blob.contains("Conceptual Overview")
                || blob.contains("Simple Network Interface")
        );
        assert!(
            blob.contains("fast")
                || blob.contains("modern")
                || blob.contains("secure")
                || blob.contains("WireGuard")
        );
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("install")
                    || h.contains("quickstart")
                    || h.contains("protocol")
                    || h.contains("donations")
            })
        }));
        let wide = layout_html_ex(html, "https://www.wireguard.com/", 5120.0, 1440.0);
        assert!(wide.title.contains("WireGuard"));
    }

    #[test]
    fn gnupg_org_is_readable() {
        let html = include_str!("../testdata/gnupg.org.html");
        let f = layout_html_ex(html, "https://gnupg.org/", 1000.0, 800.0);
        assert!(f.title.contains("GNU Privacy Guard") || f.title.contains("GnuPG"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("Download") || blob.contains("Software"));
        assert!(
            blob.contains("OpenPGP") || blob.contains("GnuPG") || blob.contains("Privacy Guard")
        );
        assert!(
            blob.contains("Documentation")
                || blob.contains("Manuals")
                || blob.contains("Reconquer your privacy")
        );
        assert!(
            blob.contains("encrypt")
                || blob.contains("Free Software")
                || blob.contains("GPG")
                || blob.contains("GnuPG")
        );
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("download")
                    || h.contains("software")
                    || h.contains("documentation")
                    || h.contains("donate")
            })
        }));
        let wide = layout_html_ex(html, "https://gnupg.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("GNU Privacy Guard") || wide.title.contains("GnuPG"));
    }

    #[test]
    fn noiseprotocol_org_is_readable() {
        let html = include_str!("../testdata/noiseprotocol.org.html");
        let f = layout_html_ex(html, "https://noiseprotocol.org/", 1000.0, 800.0);
        assert!(f.title.contains("Noise Protocol Framework") || f.title.contains("Noise"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("Resources") || blob.contains("Specification"));
        assert!(
            blob.contains("Noise Protocol Framework")
                || blob.contains("forward secrecy")
                || blob.contains("crypto protocols")
        );
        assert!(
            blob.contains("Specs") || blob.contains("Code") || blob.contains("Read Specification")
        );
        assert!(
            blob.contains("WireGuard")
                || blob.contains("WhatsApp")
                || blob.contains("identity hiding")
                || blob.contains("Noise")
        );
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("noise.html")
                    || h.contains("#resources")
                    || h.contains("index.html")
                    || h.contains("wireguard")
            })
        }));
        let wide = layout_html_ex(html, "https://noiseprotocol.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("Noise Protocol Framework") || wide.title.contains("Noise"));
    }

    #[test]
    fn bearssl_org_is_readable() {
        let html = include_str!("../testdata/bearssl.org.html");
        let f = layout_html_ex(html, "https://www.bearssl.org/", 1000.0, 800.0);
        assert!(f.title.contains("BearSSL"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("Overview") || blob.contains("SSL/TLS"));
        assert!(
            blob.contains("SSL/TLS")
                || blob.contains("TLS")
                || blob.contains("implementation of the SSL")
        );
        assert!(
            blob.contains("Download")
                || blob.contains("Documentation")
                || blob.contains("Features")
        );
        assert!(
            blob.contains("constant-time")
                || blob.contains("Constant-Time")
                || blob.contains("Project Goals")
                || blob.contains("written in C")
        );
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("goals.html")
                    || h.contains("apidoc")
                    || h.contains("constanttime")
                    || h.contains("bearssl-0.6")
            })
        }));
        let wide = layout_html_ex(html, "https://www.bearssl.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("BearSSL"));
    }

    #[test]
    fn openiked_org_is_readable() {
        let html = include_str!("../testdata/openiked.org.html");
        let f = layout_html_ex(html, "https://www.openiked.org/", 1000.0, 800.0);
        assert!(f.title.contains("OpenIKED"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("About OpenIKED") || blob.contains("Project Goals"));
        assert!(
            blob.contains("FREE")
                || blob.contains("Internet Key Exchange")
                || blob.contains("IKEv2")
        );
        assert!(blob.contains("Manual Pages") || blob.contains("Presentations"));
        assert!(blob.contains("IPsec") || blob.contains("OpenBSD") || blob.contains("IKEv2"));
        assert!(f.boxes.iter().any(|b| {
            b.href
                .as_deref()
                .is_some_and(|h| h.contains("goals.html") || h.contains("manual.html"))
        }));
        let wide = layout_html_ex(html, "https://www.openiked.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("OpenIKED"));
    }

    #[test]
    fn rfc5869_is_readable() {
        let html = include_str!("../testdata/rfc5869.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(
            f.title.contains("HKDF")
                || f.title.contains("HMAC-based")
                || f.title.contains("Key Derivation")
        );
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("HKDF") || blob.contains("HMAC-based"));
        assert!(blob.contains("Abstract"));
        assert!(blob.contains("HKDF-Extract") || blob.contains("Extract-and-Expand"));
        assert!(f.boxes.iter().any(|b| b.preserve));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert!(
            wide.title.contains("HKDF")
                || wide.title.contains("HMAC-based")
                || wide.title.contains("Key Derivation")
        );
    }

    #[test]
    fn rfc8439_is_readable() {
        let html = include_str!("../testdata/rfc8439.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("ChaCha20"));
        assert!(f.title.contains("Poly1305"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("Abstract"));
        assert!(blob.contains("ChaCha20"));
        assert!(blob.contains("Poly1305"));
        assert!(blob.contains("AEAD"));
        assert!(f.boxes.iter().any(|b| b.preserve));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert_eq!(wide.title, f.title);
    }

    #[test]
    fn list_style_none_drops_markers() {
        let html = r#"<style>ul{list-style:none} ol{list-style-type:square}</style>
<ul><li>alpha</li><li>beta</li></ul>
<ol><li>one</li></ol>"#;
        let f = layout_html(html, "", 640.0);
        let texts: Vec<&str> = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(texts.contains(&"alpha"), "{texts:?}");
        assert!(texts.contains(&"beta"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.starts_with("•")), "{texts:?}");
        assert!(
            texts
                .iter()
                .any(|t| t.starts_with("▪ ") && t.contains("one")),
            "{texts:?}"
        );
    }

    #[test]
    fn white_space_nowrap_and_pre_wrap() {
        let html = r#"<style>p{white-space:nowrap} pre{white-space:pre-wrap}</style>
<p>plain</p><pre>line1
line2</pre>"#;
        let f = layout_html(html, "", 640.0);
        let p = f.boxes.iter().find(|b| b.text == "plain").expect("p");
        assert!(p.preserve, "nowrap → no soft wrap");
        let pre = f
            .boxes
            .iter()
            .find(|b| b.text.contains("line1"))
            .expect("pre");
        assert!(!pre.preserve, "pre-wrap soft-wraps");
        assert_eq!(pre.style.white_space, frihart_style::WhiteSpace::PreWrap);
    }

    #[test]
    fn curl_se_is_readable() {
        let html = include_str!("../testdata/curl.se.html");
        let f = layout_html_ex(html, "https://curl.se/", 1000.0, 800.0);
        assert!(f.title.contains("curl"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("Download") || blob.contains("Documentation"));
        assert!(
            blob.contains("command line tool")
                || blob.contains("transferring data")
                || blob.contains("libcurl")
        );
        assert!(
            blob.contains("Protocols")
                || blob.contains("What is curl used for")
                || blob.contains("twenty billion")
        );
        assert!(
            blob.contains("libcurl") || blob.contains("8.22") || blob.contains("Documentation")
        );
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("download.html")
                    || h.contains("/docs/")
                    || h.contains("libcurl")
                    || h.contains("sponsors")
            })
        }));
        let wide = layout_html_ex(html, "https://curl.se/", 5120.0, 1440.0);
        assert!(wide.title.contains("curl"));
    }

    #[test]
    fn signal_org_is_readable() {
        let html = include_str!("../testdata/signal.org.html");
        let f = layout_html_ex(html, "https://signal.org/", 1000.0, 800.0);
        assert!(f.title.contains("Signal"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(
            blob.contains("Get Signal") || blob.contains("Developers") || blob.contains("Donate")
        );
        assert!(
            blob.contains("Speak Freely")
                || blob.contains("messaging experience")
                || blob.contains("Signal Protocol")
        );
        assert!(
            blob.contains("Why use Signal")
                || blob.contains("end-to-end")
                || blob.contains("No ads")
        );
        assert!(
            blob.contains("nonprofit")
                || blob.contains("Free for Everyone")
                || blob.contains("Donate")
        );
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("/download/")
                    || h.contains("/docs/")
                    || h.contains("/donate/")
                    || h.contains("support.signal.org")
            })
        }));
        let wide = layout_html_ex(html, "https://signal.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("Signal"));
    }

    #[test]
    fn c2sp_org_age_is_readable() {
        let html = include_str!("../testdata/c2sp.org-age.html");
        let f = layout_html_ex(html, "https://c2sp.org/age", 1000.0, 800.0);
        assert!(f.title.contains("age") && f.title.contains("C2SP"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("age") || blob.contains("C2SP"));
        assert!(
            blob.contains("file encryption")
                || blob.contains("pluggable recipients")
                || blob.contains("Encrypted file format")
        );
        assert!(
            blob.contains("Native recipient")
                || blob.contains("X25519")
                || blob.contains("ChaCha20")
                || blob.contains("age-encryption.org/v1")
        );
        assert!(
            blob.contains("ASCII armor")
                || blob.contains("Test vectors")
                || blob.contains("Conventions used")
        );
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("/age@")
                    || h.contains("age-encryption.org")
                    || h.contains("rfc7539")
                    || h.contains("FiloSottile")
            })
        }));
        let wide = layout_html_ex(html, "https://c2sp.org/age", 5120.0, 1440.0);
        assert!(wide.title.contains("age") && wide.title.contains("C2SP"));
    }

    #[test]
    fn torproject_org_is_readable() {
        let html = include_str!("../testdata/torproject.org.html");
        let f = layout_html_ex(html, "https://www.torproject.org/", 1000.0, 800.0);
        assert!(f.title.contains("Tor Project") || f.title.contains("Anonymity"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(
            blob.contains("Browse Privately")
                || blob.contains("Explore Freely")
                || blob.contains("Download Tor Browser")
        );
        assert!(
            blob.contains("Defend yourself")
                || blob.contains("tracking and surveillance")
                || blob.contains("Circumvent censorship")
        );
        assert!(
            blob.contains("BLOCK TRACKERS")
                || blob.contains("MULTI-LAYERED ENCRYPTION")
                || blob.contains("RESIST FINGERPRINTING")
        );
        assert!(
            blob.contains("501")
                || blob.contains("nonprofit")
                || blob.contains("human rights")
                || blob.contains("About")
        );
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("/download/")
                    || h.contains("download.torproject.org")
                    || h.contains("/about/")
                    || h.contains("donate.torproject.org")
            })
        }));
        let wide = layout_html_ex(html, "https://www.torproject.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("Tor Project") || wide.title.contains("Anonymity"));
    }

    #[test]
    fn i2pd_website_is_readable() {
        let html = include_str!("../testdata/i2pd.website.html");
        let f = layout_html_ex(html, "https://i2pd.website/", 1000.0, 800.0);
        assert!(f.title.contains("Invisible Internet Protocol Daemon") || f.title.contains("i2pd"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(
            blob.contains("Network without borders")
                || blob.contains("Invisible Internet Protocol")
        );
        assert!(
            blob.contains("full-featured C++")
                || blob.contains("I2P Daemon")
                || blob.contains("i2pd")
        );
        assert!(
            blob.contains("anonymous")
                || blob.contains("end-to-end encrypted")
                || blob.contains("without restrictions")
        );
        assert!(
            blob.contains("Downloads")
                || blob.contains("Documentation")
                || blob.contains("Free from censorship")
        );
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("github.com/PurpleI2P/i2pd")
                    || h.contains("i2pd.readthedocs.io")
                    || h.contains("#donations")
            })
        }));
        let wide = layout_html_ex(html, "https://i2pd.website/", 5120.0, 1440.0);
        assert!(
            wide.title.contains("Invisible Internet Protocol Daemon")
                || wide.title.contains("i2pd")
        );
    }

    #[test]
    fn mullvad_net_is_readable() {
        let html = include_str!("../testdata/mullvad.net.html");
        let f = layout_html_ex(html, "https://mullvad.net/", 1000.0, 800.0);
        assert!(f.title.contains("Mullvad") || f.title.contains("Privacy is for the people"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(
            blob.contains("Privacy is for the people") || blob.contains("free and open society")
        );
        assert!(
            blob.contains("Mullvad VPN")
                || blob.contains("Mullvad Browser")
                || blob.contains("mass surveillance")
        );
        assert!(
            blob.contains("No logging")
                || blob.contains("Anonymous accounts")
                || blob.contains("€5/month")
                || blob.contains("5/month")
        );
        assert!(
            blob.contains("Why privacy matters")
                || blob.contains("Downloads")
                || blob.contains("Get started")
        );
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("/vpn")
                    || h.contains("/browser")
                    || h.contains("/download")
                    || h.contains("/why-privacy-matters")
                    || h.contains("/account/create")
            })
        }));
        let wide = layout_html_ex(html, "https://mullvad.net/", 5120.0, 1440.0);
        assert!(wide.title.contains("Mullvad") || wide.title.contains("Privacy is for the people"));
    }

    #[test]
    fn privacyguides_org_is_readable() {
        let html = include_str!("../testdata/privacyguides.org.html");
        let f = layout_html_ex(html, "https://www.privacyguides.org/", 1000.0, 800.0);
        assert!(f.title.contains("Privacy Guides"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(
            blob.contains("Privacy Guides")
                || blob.contains("human right")
                || blob.contains("Knowledge Base")
        );
        assert!(
            blob.contains("Knowledge Base")
                || blob.contains("Articles")
                || blob.contains("Videos")
                || blob.contains("About")
        );
        assert!(
            blob.contains("Trustworthy Reviews")
                || blob.contains("Community-Built")
                || blob.contains("This Week in Privacy")
                || blob.contains("Activism")
        );
        assert!(
            blob.contains("Become a member")
                || blob.contains("Stay connected")
                || blob.contains("recommendations")
        );
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("/en/")
                    || h.contains("/videos/")
                    || h.contains("/en/about")
                    || h.contains("why-privacy-matters")
                    || h.contains("discuss.privacyguides")
            })
        }));
        let wide = layout_html_ex(html, "https://www.privacyguides.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("Privacy Guides"));
    }

    #[test]
    fn tails_net_is_readable() {
        let html = include_str!("../testdata/tails.net.html");
        let f = layout_html_ex(html, "https://tails.net/", 1000.0, 800.0);
        assert!(f.title.contains("Tails"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("portable operating system"));
        assert!(blob.contains("surveillance and censorship"));
        assert!(blob.contains("Who uses Tails"));
        assert!(blob.contains("Install Tails") || blob.contains("How Tails works"));
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("install") || h.contains("doc") || h.contains("support")
            })
        }));
        let wide = layout_html_ex(html, "https://tails.net/", 5120.0, 1440.0);
        assert!(wide.title.contains("Tails"));
    }

    #[test]
    fn sequoia_pgp_org_is_readable() {
        let html = include_str!("../testdata/sequoia-pgp.org.html");
        let f = layout_html_ex(html, "https://www.sequoia-pgp.org/", 1000.0, 800.0);
        assert!(f.title.contains("Sequoia"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("OpenPGP"));
        assert!(blob.contains("Rust") || blob.contains("new OpenPGP Library"));
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("sequoia") || h.contains("openpgp") || h.contains("blog")
            })
        }));
        let wide = layout_html_ex(html, "https://www.sequoia-pgp.org/", 5120.0, 1440.0);
        assert!(wide.title.contains("Sequoia"));
    }

    #[test]
    fn grapheneos_org_is_readable() {
        let html = include_str!("../testdata/grapheneos.org.html");
        let f = layout_html_ex(html, "https://grapheneos.org/", 1000.0, 800.0);
        assert!(f.title.contains("GrapheneOS"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("private and secure"));
        assert!(blob.contains("Android app compatibility"));
        assert!(
            blob.contains("sandboxing")
                || blob.contains("non-profit")
                || blob.contains("open source")
        );
        assert!(blob.contains("No Google") || blob.contains("Play services"));
        assert!(blob.contains("Install") || blob.contains("Features"));
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("/install") || h.contains("/features") || h.contains("/faq")
            })
        }));
        let wide = layout_html_ex(html, "https://grapheneos.org/", 5120.0, 1440.0);
        assert_eq!(wide.title, f.title);
    }

    #[test]
    fn openssl_org_is_readable() {
        let html = include_str!("../testdata/openssl.org.html");
        let f = layout_html_ex(html, "https://www.openssl.org/", 1000.0, 800.0);
        assert!(f.title.contains("OpenSSL"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("security and privacy"));
        assert!(blob.contains("fundamental human right") || blob.contains("human right"));
        assert!(blob.contains("OpenSSL Library") || blob.contains("Library"));
        assert!(blob.contains("FAQ") || blob.contains("About"));
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("/faq") || h.contains("openssl-library.org") || h.contains("/about")
            })
        }));
        let wide = layout_html_ex(html, "https://www.openssl.org/", 5120.0, 1440.0);
        assert_eq!(wide.title, f.title);
    }

    #[test]
    fn libreboot_org_is_readable() {
        let html = include_str!("../testdata/libreboot.org.html");
        let f = layout_html_ex(html, "", 1000.0, 800.0);
        assert!(f.title.contains("Libreboot"));
        let blob: String = f.boxes.iter().map(|b| b.text.as_str()).collect();
        assert!(blob.contains("Free and Open Source BIOS/UEFI boot firmware"));
        assert!(blob.contains("coreboot distribution"));
        assert!(blob.contains("Why use Libreboot?"));
        assert!(blob.contains("Libreboot is not a fork of coreboot"));
        assert!(blob.contains("Libreboot 26.11") || blob.contains("26.11"));
        assert!(f.boxes.iter().any(|b| {
            b.href.as_deref().is_some_and(|h| {
                h.contains("/faq.html") || h.contains("/download.html") || h.contains("/docs/")
            })
        }));
        let wide = layout_html_ex(html, "", 5120.0, 1440.0);
        assert_eq!(wide.title, f.title);
    }
}
