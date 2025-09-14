use std::{collections::HashMap, ops::Range};

use fontdb::{Database, Family, Query, Weight};
use harfrust::{Direction, GlyphBuffer, GlyphInfo, Language, Script, ShapePlan, ShapePlanKey, Shaper, ShaperBuilder, ShaperData, ShaperInstance, UnicodeBuffer};
use icu::{collections::codepointtrie::TrieValue, segmenter::LineSegmenter};
use raqote::{DrawOptions, DrawTarget, PathBuilder, SolidSource, StrokeStyle, Transform};
use skrifa::{font, metrics::Metrics, outline::{self, DrawSettings, OutlinePen}, prelude::{LocationRef, Size}, raw::tables::{glyf::PointCoord, layout}, FontRef, GlyphId, MetadataProvider};

#[derive(Clone, Copy, Default)]
struct Style {
    font_id: fontdb::ID,
    font_size: f32,
}

impl Style {
    fn with_font_id(self, font_id: fontdb::ID) -> Self {
        Self { font_id, ..self }
    }

    fn with_font_size(self, font_size: f32) -> Self {
        Self { font_size, ..self }
    }
}

struct InlineBox {
    width: f32,
    height: f32,
}

impl InlineBox {
    fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

enum InlineLayoutUnit {
    TextRun(TextRun),
    Box(InlineBox),
}

struct InlineLayoutNode {
    unit: InlineLayoutUnit,
}

impl InlineLayoutNode {
    fn new(unit: InlineLayoutUnit) -> Self {
        Self { unit }
    }
}


struct TextRun {
    text: String,
    style: Style,
    direction: Direction,
}

impl TextRun {
    fn new(text: String, style: Style, direction: Direction) -> Self {
        Self { text, style, direction }
    }

    fn break_into_segments(&self) -> Vec<TextRunSegment> {
        let segmenter = LineSegmenter::new_auto(Default::default());
        let iter = segmenter.segment_str(&self.text);
        let mut old = 0;
        let mut segments = Vec::new();
        for segment in iter {
            let start = segment;
            if start > old {
                segments.push(TextRunSegment {
                    range: old..start,
                })
            }
            old = segment;
        }
        segments
    }
}

struct TextRunSegment {
    range: Range<usize>,
}

impl TextRunSegment {
    fn shape(&self, run: &TextRun, shaper: &Shaper, shape_plan: &ShapePlan) -> GlyphBuffer {
        let mut buffer = UnicodeBuffer::new();
        let start = self.range.start;
        let end = self.range.end;
        let slice = &run.text[start..end];
        buffer.push_str(slice);
        buffer.set_direction(Direction::LeftToRight);
        return shaper.shape_with_plan(shape_plan, buffer, &[]);
    }
}

fn scale(point: f32, pixels_per_em: f32, units_per_em: i32) -> f32 {
    point / units_per_em as f32 * pixels_per_em
}

struct ResolvedStyle {
    style: Style,
    metrics: Metrics,
    units_per_em: i32,
}


enum LayoutUnit {
    Glyph((GlyphBuffer, ResolvedStyle)),
    Box(InlineBox),
    LineBreak
}

struct Rect {
    origin: F32x2,
    size: F32x2,
}

struct F32x2 {
    x: f32,
    y: f32,
}

impl F32x2 {
    fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    fn width(&self) -> f32 {
        self.x
    }

    fn height(&self) -> f32 {
        self.y
    }
}

struct LayoutNode {
    unit: LayoutUnit,
    frame: Rect,
    ascent: f32,
    descent: f32,
}

fn main() {
    let mut fontdb = Database::new();
    fontdb.load_system_fonts();

    let mut query = Query::default();
    query.families = &[Family::SansSerif];
    query.weight = Weight::NORMAL;

    let font_id = fontdb.query(&query).unwrap();

    let run = TextRun::new("Hello, ".to_string(), Style::default().with_font_id(font_id).with_font_size(16.0), Direction::LeftToRight);
    let inline_box = InlineBox::new(20.0, 0.0);
    let run2 = TextRun::new("World! 33333 ".to_string(), Style::default().with_font_id(font_id).with_font_size(24.0), Direction::LeftToRight);
    let inline_box2 = InlineBox::new(50.0, 0.0);
    let run3 = TextRun::new("44444 55555".to_string(), Style::default().with_font_id(font_id).with_font_size(24.0), Direction::LeftToRight);

    let runs = [
        InlineLayoutNode::new(InlineLayoutUnit::TextRun(run)), 
        InlineLayoutNode::new(InlineLayoutUnit::Box(inline_box)), 
        InlineLayoutNode::new(InlineLayoutUnit::TextRun(run2)),
        InlineLayoutNode::new(InlineLayoutUnit::Box(inline_box2)),
        InlineLayoutNode::new(InlineLayoutUnit::TextRun(run3))
    ];

    let mut layout_units = Vec::new();
    let mut shaper_plan_cache = ShaperPlanCache::new();

    for run in runs {
        match &run.unit {
            InlineLayoutUnit::TextRun(run) => {
                layout_text_run(run, &mut layout_units, &fontdb, &mut shaper_plan_cache);
            }
            InlineLayoutUnit::Box(_) => {
                match run.unit {
                    InlineLayoutUnit::Box(box_node) => {
                        layout_units.push(LayoutUnit::Box(box_node));
                    }
                    _ => { }
                }
            }
        }
    }
    
    // IFC Layout
    // (200, 100)

    let width_limit = 200.0;

    let mut current_line_width = 0.0;
    let mut current_line_box_height: f32 = 0.0;
    let line_spacing = 1.0;
    let mut nodes: Vec<LayoutNode> = Vec::with_capacity(layout_units.len());
    let mut lines: Vec<Vec<usize>> = Vec::with_capacity(layout_units.len());
    let mut current_line: Vec<usize> = Vec::with_capacity(layout_units.len());

    for unit in layout_units {
        match &unit {
            LayoutUnit::Glyph((glyph, resolved_style)) => {
                let width = calculate_glyph_width(&glyph, resolved_style.style.font_size, resolved_style.units_per_em);
                let metrics = resolved_style.metrics;
                let height = metrics.ascent - metrics.descent;
                current_line_box_height = current_line_box_height.max(height);

                let index = nodes.len();

                if current_line_width + width > width_limit {
                    lines.push(current_line);
                    current_line = Vec::new();
                    current_line_width = 0.0;
                    nodes.push(LayoutNode {
                        unit: unit,
                        frame: Rect { origin: F32x2::new(current_line_width, 0.0), size: F32x2::new(width, height) },
                        ascent: metrics.ascent,
                        descent: metrics.descent,
                    });
                    current_line_width += width;
                    current_line.push(index);
                } else {
                    nodes.push(LayoutNode {
                        unit: unit,
                        frame: Rect { origin: F32x2::new(current_line_width, 0.0), size: F32x2::new(width, height) },
                        ascent: metrics.ascent,
                        descent: metrics.descent,
                    });
                    current_line_width += width;
                    current_line.push(index);
                }
            }
            LayoutUnit::Box(box_node) => {
                current_line_box_height = current_line_box_height.max(box_node.height);

                let index = nodes.len();
                let width = box_node.width;
                let height = box_node.height;

                if current_line_width + width > width_limit {
                    lines.push(current_line);
                    current_line = Vec::new();
                    current_line_width = 0.0;
                    nodes.push(LayoutNode {
                        unit: unit,
                        frame: Rect { origin: F32x2::new(current_line_width, 0.0), size: F32x2::new(width, height) },
                        ascent: height,
                        descent: 0.0,
                    });
                    current_line_width += width;
                    current_line.push(index);
                } else {
                    nodes.push(LayoutNode {
                        unit: unit,
                        frame: Rect { origin: F32x2::new(current_line_width, 0.0), size: F32x2::new(width, height) },
                        ascent: height,
                        descent: 0.0,
                    });
                    current_line_width += width;
                    current_line.push(index);
                }
            }
            LayoutUnit::LineBreak => {
                lines.push(current_line);
                current_line = Vec::new();
                current_line_width = 0.0;
            }
        }
    }
    lines.push(current_line);

    // Fix all lines
    // let mut current_y = 0.0;

    let mut previous_baseline = 0.0;

    for line in lines {
        let mut max_ascent: f32 = 0.0;
        let mut max_descent: f32 = 0.0;
        for segment in &line {
            max_ascent = max_ascent.max(nodes[*segment].ascent);
            max_descent = max_descent.min(nodes[*segment].descent);
        }
        let line_height = max_ascent - max_descent;

        let this_line_height = line_height * line_spacing;
        let extra_y = (this_line_height - line_height) / 2.0;

        for segment in &line {
            let node = &mut nodes[*segment];
            let y = previous_baseline + max_ascent - node.ascent + extra_y;
            node.frame.origin.y = y;

            if let LayoutUnit::Box(box_node) = &mut node.unit {
                if box_node.height == 0.0 {
                    box_node.height = this_line_height;
                    node.ascent = max_ascent;
                    node.descent = max_descent;
                    node.frame.origin.y = previous_baseline + max_ascent - node.ascent + extra_y;
                }
            }
        }

        previous_baseline += this_line_height;
    }

    // Draw
    let mut dt = DrawTarget::new(200, 100);
    let mut options = DrawOptions::new();
    options.antialias = raqote::AntialiasMode::Gray;

    for node in nodes {
        match node.unit {
            LayoutUnit::Glyph((glyph, resolved_style)) => {
                fontdb.with_face_data(resolved_style.style.font_id, |data, _| {
                    let font_ref = FontRef::new(&data).unwrap();
                    let outlines = font_ref.outline_glyphs();
                    let len = glyph.glyph_infos().len();
                    let mut x_offset = node.frame.origin.x;
                    for i in 0..len {
                        let outline = outlines.get(GlyphId::new(glyph.glyph_infos()[i].glyph_id)).unwrap();
                        let mut pen = PathPen { builder: PathBuilder::new() };
                        let font_size = resolved_style.style.font_size;
                        outline.draw(DrawSettings::unhinted(Size::new(font_size), LocationRef::default()), &mut pen).unwrap();
                        let mut path = pen.builder.finish();
                        x_offset += scale(glyph.glyph_positions()[i].x_offset.to_f32(), font_size, resolved_style.units_per_em);
                        path = path.transform(&Transform::from_array([1.0, 0.0, 0.0, -1.0, x_offset, node.frame.origin.y + node.frame.size.y]));
                        x_offset += scale(glyph.glyph_positions()[i].x_advance.to_f32(), font_size, resolved_style.units_per_em);
                        dt.fill(&path, &raqote::Source::Solid(SolidSource::from_unpremultiplied_argb(255, 0, 0, 0)), &options);
                    }
                });
            }
            LayoutUnit::Box(box_node) => {
                let width = box_node.width;
                let height = box_node.height;
                let x = node.frame.origin.x;
                let y = node.frame.origin.y;
                dt.fill_rect(x, y, width, height, &raqote::Source::Solid(SolidSource::from_unpremultiplied_argb(255, 255, 0, 0)), &options);
            }
            _ => { }
        }
    }

    dt.write_png("output.png").unwrap();
}

struct ShaperPlanCache {
    plans: Vec<ShapePlan>
}

impl ShaperPlanCache {
    fn new() -> Self {
        Self { plans: Vec::new() }
    }

    fn get_plan(&mut self, direction: Direction, script: Option<Script>, language: Option<&Language>, shaper: &Shaper) -> &ShapePlan {
        let plan_key = ShapePlanKey::new(script, direction).language(language);
        for (idx, plan) in self.plans.iter().enumerate() {
            if plan_key.matches(plan) {
                return &self.plans[idx];
            }
        }
        // Build
        let plan = ShapePlan::new(shaper, direction, script, language, &[]);
        self.plans.push(plan);
        &self.plans[self.plans.len() - 1]
    }
}

fn layout_text_run(run: &TextRun, layout_units: &mut Vec<LayoutUnit>, font_db: &Database, shaper_plan_cache: &mut ShaperPlanCache) {
    let segments = run.break_into_segments();
    font_db.with_face_data(run.style.font_id, |data, _| {
        let font_ref = FontRef::new(&data).unwrap();
        let shaper_instance = ShaperData::new(&font_ref);
        let shaper = shaper_instance.shaper(&font_ref).build();

        for segment in segments {
            let shape_plan = shaper_plan_cache.get_plan(Direction::LeftToRight, None, None, &shaper);
            let glyphs = segment.shape(&run, &shaper, &shape_plan);
            layout_units.push(LayoutUnit::Glyph((glyphs, ResolvedStyle { style: run.style, metrics: font_ref.metrics(Size::new(run.style.font_size), LocationRef::default()), units_per_em: shaper.units_per_em() })));
        }
    }).unwrap();
}

struct PathPen {
    builder: PathBuilder,
}

impl OutlinePen for PathPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.builder.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.builder.line_to(x, y);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.builder.quad_to(cx0, cy0, x, y);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.builder.cubic_to(cx0, cy0, cx1, cy1, x, y);
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

fn calculate_glyph_width(glyph_buffer: &GlyphBuffer, font_size_in_pixels_per_em: f32, units_per_em: i32) -> f32 {
    let mut width = 0;
    for glyph in glyph_buffer.glyph_positions() {
        width += glyph.x_offset.to_u32();
        width += glyph.x_advance.to_u32();
    }
    return scale(width as f32, font_size_in_pixels_per_em, units_per_em);
}
