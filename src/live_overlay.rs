use crate::{
    annotations::{
        Annotation, AnnotationDocument, HighlightStyle, SelectionRect, TextFont, Tool,
        snap_endpoint,
    },
    overlay::{ActivePopover, StyleTarget, dist},
    render::LiveTextCaretView,
    settings::AppSettings,
};

pub const LIVE_TOOLS: &[Tool] = &[
    Tool::Select,
    Tool::Pen,
    Tool::Line,
    Tool::Arrow,
    Tool::Rect,
    Tool::Ellipse,
    Tool::Highlighter,
    Tool::Text,
    Tool::Step,
];

#[derive(Debug, Clone)]
pub struct LiveTextDraft {
    pub editing_index: Option<usize>,
    pub pos: [f32; 2],
    pub max_width: f32,
    pub fixed_width: bool,
    pub text: String,
    pub color: [u8; 4],
    pub font: TextFont,
    pub font_size: f32,
    pub bg_color: Option<[u8; 4]>,
}

#[derive(Debug, Clone)]
enum LiveDrag {
    DrawAnnotation {
        draft: Annotation,
    },
    MoveAnnotation {
        index: usize,
        last_pos: [f32; 2],
        snapshotted: bool,
    },
    ResizeEndpoint {
        index: usize,
        is_start: bool,
        snapshotted: bool,
    },
    ResizeText {
        index: usize,
        start_y: f32,
        start_size: f32,
        snapshotted: bool,
    },
    ResizeTextWidth {
        index: usize,
        snapshotted: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveCursor {
    Arrow,
    Crosshair,
    Text,
    Move,
    ResizeNwSe,
    ResizeEw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveKey {
    Escape,
    Enter,
    Backspace,
    Delete,
    Char(char),
}

pub struct LiveAnnotationState {
    pub region: SelectionRect,
    pub doc: AnnotationDocument,
    pub draw_active: bool,
    pub marks_visible: bool,
    pub tool: Tool,
    pub color: [u8; 4],
    pub stroke: f32,
    pub text_font: TextFont,
    pub font_size: f32,
    pub text_bg_enabled: bool,
    pub text_bg_color: [u8; 4],
    pub shape_fill_enabled: bool,
    pub shape_fill_color: [u8; 4],
    pub highlighter_alpha: u8,
    pub text_ink: [u8; 4],
    pub highlight_color: [u8; 4],
    pub highlight_style: HighlightStyle,
    pub palette: [[u8; 4]; 8],
    pub(crate) popover_target: ActivePopover,
    drag: Option<LiveDrag>,
    pub text_draft: Option<LiveTextDraft>,
    pub dirty_marks: bool,
    pub dirty_chrome: bool,
    pub marks_version: u64,
    pub committed_version: u64,
    pub dragging_now: bool,
}

impl LiveAnnotationState {
    pub fn new(region: SelectionRect, settings: &AppSettings) -> Self {
        Self {
            region,
            doc: AnnotationDocument::default(),
            draw_active: false,
            marks_visible: true,
            tool: Tool::Arrow,
            color: settings.default_color,
            stroke: settings.default_stroke,
            text_font: settings.text_font.available(),
            font_size: settings.default_font_size,
            text_bg_enabled: settings.text_bg_enabled,
            text_bg_color: settings.text_bg_color,
            shape_fill_enabled: settings.shape_fill_enabled,
            shape_fill_color: settings.shape_fill_color,
            highlighter_alpha: settings.highlighter_alpha,
            text_ink: settings.text_ink,
            highlight_color: settings.highlight_color,
            highlight_style: settings.highlight_style,
            palette: settings.palette,
            popover_target: ActivePopover::None,
            drag: None,
            text_draft: None,
            dirty_marks: true,
            dirty_chrome: true,
            marks_version: 0,
            committed_version: 0,
            dragging_now: false,
        }
    }

    pub fn persist_preferences(&self, settings: &mut AppSettings) {
        settings.default_color = self.color;
        settings.default_stroke = self.stroke;
        settings.text_font = self.text_font;
        settings.default_font_size = self.font_size;
        settings.text_bg_enabled = self.text_bg_enabled;
        settings.text_bg_color = self.text_bg_color;
        settings.shape_fill_enabled = self.shape_fill_enabled;
        settings.shape_fill_color = self.shape_fill_color;
        settings.highlighter_alpha = self.highlighter_alpha;
        settings.text_ink = self.text_ink;
        settings.highlight_color = self.highlight_color;
        settings.highlight_style = self.highlight_style;
        settings.palette = self.palette;
    }

    fn mark_marks_dirty(&mut self) {
        self.dirty_marks = true;
        self.marks_version = self.marks_version.wrapping_add(1);
    }

    fn mark_committed_dirty(&mut self) {
        self.committed_version = self.committed_version.wrapping_add(1);
        self.mark_marks_dirty();
    }

    fn mark_all_dirty(&mut self) {
        self.mark_committed_dirty();
        self.dirty_chrome = true;
    }

    pub(crate) fn style_target(&self) -> StyleTarget {
        if self.text_draft.is_some() {
            return StyleTarget::Text;
        }
        if let Some(idx) = self.doc.selected
            && let Some(item) = self.doc.items.get(idx)
        {
            return match item {
                Annotation::Text { .. } => StyleTarget::Text,
                Annotation::Rect { .. } | Annotation::Ellipse { .. } => StyleTarget::Shape,
                Annotation::Highlighter { .. } => StyleTarget::Highlighter,
                _ => StyleTarget::None,
            };
        }
        match self.tool {
            Tool::Text => StyleTarget::Text,
            Tool::Rect | Tool::Ellipse => StyleTarget::Shape,
            Tool::Highlighter => StyleTarget::Highlighter,
            _ => StyleTarget::None,
        }
    }

    pub fn active_ink(&self) -> [u8; 4] {
        if let Some(d) = &self.text_draft {
            return d.color;
        }
        if let Some(mark) = self.doc.selected.and_then(|i| self.doc.items.get(i))
            && let Some(mut ink) = mark.ink()
        {
            ink[3] = 255;
            return ink;
        }
        match self.tool {
            Tool::Text => self.text_ink,
            Tool::Highlighter => self.highlight_color,
            _ => self.color,
        }
    }

    pub fn apply_color(&mut self, rgba: [u8; 4], fill: bool) {
        let target = self.style_target();
        let mut next = rgba;
        if fill {
            let bg = if target == StyleTarget::Text {
                &mut self.text_bg_color
            } else {
                &mut self.shape_fill_color
            };
            next[3] = bg[3];
            *bg = next;
        } else {
            match target {
                StyleTarget::Text => self.text_ink = rgba,
                StyleTarget::Highlighter => self.highlight_color = rgba,
                _ => self.color = rgba,
            }
        }
        if let Some(d) = &mut self.text_draft {
            if fill {
                next[3] = d.bg_color.unwrap_or(next)[3];
                d.bg_color = Some(next);
            } else {
                d.color = next;
            }
        } else if let Some(i) = self.doc.selected
            && i < self.doc.items.len()
        {
            self.doc.snapshot();
            if let Some(item) = self.doc.items.get_mut(i) {
                match item {
                    Annotation::Text { bg_color: bg, .. }
                    | Annotation::Ellipse { fill: bg, .. }
                    | Annotation::Rect { fill: bg, .. }
                        if fill =>
                    {
                        next[3] = bg.unwrap_or(next)[3];
                        *bg = Some(next);
                    }
                    _ if !fill => {
                        if let Some(color) = item.ink() {
                            next[3] = color[3];
                        }
                        item.set_color(next);
                    }
                    _ => {}
                }
            }
        }
        self.mark_all_dirty();
    }

    pub fn set_tool(&mut self, tool: Tool) {
        let tool = if tool == Tool::Blur { Tool::Arrow } else { tool };
        if self.text_draft.is_some() && tool != Tool::Text {
            self.commit_text_draft();
        }
        self.tool = tool;
        self.draw_active = true;
        if tool != Tool::Select {
            self.doc.selected = None;
        }
        self.drag = None;
        self.dragging_now = false;
        self.dirty_chrome = true;
    }

    pub fn set_interact_mode(&mut self) {
        self.commit_text_draft();
        self.drag = None;
        self.dragging_now = false;
        self.doc.selected = None;
        self.draw_active = false;
        self.mark_all_dirty();
    }

    pub fn toggle_draw_mode(&mut self) {
        if self.draw_active {
            self.set_interact_mode();
        } else {
            if self.tool == Tool::Blur {
                self.tool = Tool::Arrow;
            }
            self.draw_active = true;
            self.dirty_chrome = true;
        }
    }

    pub fn toggle_visibility(&mut self) {
        self.marks_visible = !self.marks_visible;
        self.mark_committed_dirty();
    }

    pub fn clear_all(&mut self) {
        self.commit_text_draft();
        self.drag = None;
        self.dragging_now = false;
        if !self.doc.items.is_empty() {
            self.doc.snapshot();
            self.doc.items.clear();
            self.doc.selected = None;
            self.mark_all_dirty();
        }
    }

    pub fn undo(&mut self) -> bool {
        self.commit_text_draft();
        if self.doc.undo() {
            self.mark_all_dirty();
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        self.commit_text_draft();
        if self.doc.redo() {
            self.mark_all_dirty();
            true
        } else {
            false
        }
    }

    pub fn delete_selected(&mut self) -> bool {
        if self.doc.delete_selected() {
            self.mark_all_dirty();
            true
        } else {
            false
        }
    }

    pub fn commit_text_draft(&mut self) {
        let Some(draft) = self.text_draft.take() else {
            return;
        };
        let trimmed = draft.text.trim_end();
        if trimmed.is_empty() {
            if let Some(idx) = draft.editing_index
                && idx < self.doc.items.len()
            {
                self.doc.snapshot();
                self.doc.items.remove(idx);
                self.doc.selected = None;
            }
            self.mark_all_dirty();
            return;
        }
        let item = Annotation::Text {
            pos: draft.pos,
            max_width: draft.max_width,
            fixed_width: draft.fixed_width,
            content: trimmed.to_string(),
            color: draft.color,
            font: draft.font,
            font_size: draft.font_size,
            bg_color: draft.bg_color,
        };
        if let Some(idx) = draft.editing_index
            && idx < self.doc.items.len()
        {
            self.doc.snapshot();
            self.doc.items[idx] = item;
            self.doc.selected = Some(idx);
        } else {
            self.doc.push(item);
        }
        self.text_font = draft.font;
        self.font_size = draft.font_size;
        self.text_ink = draft.color;
        self.text_bg_enabled = draft.bg_color.is_some();
        if let Some(bg) = draft.bg_color {
            self.text_bg_color = bg;
        }
        self.mark_all_dirty();
    }

    pub fn open_text_draft_for_existing(&mut self, idx: usize) {
        let Some(Annotation::Text {
            pos,
            max_width,
            fixed_width,
            content,
            color,
            font,
            font_size,
            bg_color,
        }) = self.doc.items.get(idx).cloned()
        else {
            return;
        };
        self.tool = Tool::Text;
        self.text_ink = color;
        self.text_font = font;
        self.font_size = font_size;
        self.text_bg_enabled = bg_color.is_some();
        if let Some(bg) = bg_color {
            self.text_bg_color = bg;
        }
        self.text_draft = Some(LiveTextDraft {
            editing_index: Some(idx),
            pos,
            max_width,
            fixed_width,
            text: content,
            color,
            font,
            font_size,
            bg_color,
        });
        self.mark_all_dirty();
    }

    fn open_new_text_draft_at(&mut self, pos_phys: [f32; 2]) {
        let sel = self.region;
        let min_w = (sel.width as f32 - 20.0).clamp(48.0, 200.0);
        let max_x = (sel.right() as f32 - min_w - 10.0).max(sel.x as f32 + 10.0);
        let x = pos_phys[0].clamp(sel.x as f32 + 10.0, max_x);
        let min_h = (self.font_size * 1.6).min((sel.height as f32 - 16.0).max(18.0));
        let max_y = (sel.bottom() as f32 - min_h - 8.0).max(sel.y as f32 + 8.0);
        let y = pos_phys[1].clamp(sel.y as f32 + 8.0, max_y);
        let max_width = (sel.right() as f32 - x - 10.0).max(48.0);
        self.text_draft = Some(LiveTextDraft {
            editing_index: None,
            pos: [x, y],
            max_width,
            fixed_width: false,
            text: String::new(),
            color: self.text_ink,
            font: self.text_font,
            font_size: self.font_size,
            bg_color: self.text_bg_enabled.then_some(self.text_bg_color),
        });
        self.mark_all_dirty();
    }

    pub fn selected_item(&self) -> Option<&Annotation> {
        if self.text_draft.is_some() {
            return None;
        }
        self.doc.selected.and_then(|i| self.doc.items.get(i))
    }

    pub fn text_caret_view(&self) -> Option<LiveTextCaretView> {
        let draft = self.text_draft.as_ref()?;
        let layout = draft.font.label_layout(
            &draft.text,
            draft.font_size,
            draft.max_width,
            draft.fixed_width,
        );
        let (min, max) = layout.bounds(draft.pos);
        let last_line = layout.lines.last().map(String::as_str).unwrap_or("");
        let (_, last_w) = draft.font.layout(last_line, draft.font_size, draft.max_width);
        let cx = (min[0] + max[0]) * 0.5 + last_w * 0.5 + 1.5;
        let row_idx = layout.lines.len().saturating_sub(1);
        let row_y = draft.pos[1] + row_idx as f32 * layout.line_height;
        Some(LiveTextCaretView {
            min,
            max,
            caret_top: [cx, row_y + 2.0],
            caret_bottom: [cx, row_y + draft.font_size * 1.08],
        })
    }

    pub fn committed_render_items(&self) -> Vec<Annotation> {
        let mut out = Vec::with_capacity(self.doc.items.len() + 1);
        let editing = self.text_draft.as_ref().and_then(|d| d.editing_index);
        for (idx, item) in self.doc.items.iter().enumerate() {
            if editing == Some(idx) {
                continue;
            }
            out.push(item.clone());
        }
        if let Some(draft) = &self.text_draft
            && !draft.text.is_empty()
        {
            out.push(Annotation::Text {
                font: draft.font,
                pos: draft.pos,
                max_width: draft.max_width,
                fixed_width: draft.fixed_width,
                content: draft.text.clone(),
                color: draft.color,
                font_size: draft.font_size,
                bg_color: draft.bg_color,
            });
        }
        out
    }

    pub fn active_draft_item(&self) -> Option<Annotation> {
        if let Some(LiveDrag::DrawAnnotation { draft }) = &self.drag {
            Some(draft.clone())
        } else {
            None
        }
    }

    pub fn render_items(&self) -> Vec<Annotation> {
        let mut out = self.committed_render_items();
        if let Some(draft) = self.active_draft_item() {
            out.push(draft);
        }
        out
    }

    pub fn notify_style_changed(&mut self) {
        self.mark_all_dirty();
    }

    pub fn cursor_at(&self, pos_phys: [f32; 2]) -> LiveCursor {
        if !self.draw_active {
            return LiveCursor::Arrow;
        }
        if self.tool == Tool::Select {
            let tol = 10.0;
            if let Some(item) = self.selected_item() {
                match item {
                    Annotation::Line { start, end, .. }
                    | Annotation::Arrow { start, end, .. } => {
                        if dist(pos_phys, *start) <= tol || dist(pos_phys, *end) <= tol {
                            return LiveCursor::ResizeNwSe;
                        }
                    }
                    Annotation::Text { .. } => {
                        let (bmin, bmax) = item.bounding_box();
                        let mid_y = (bmin[1] + bmax[1]) * 0.5;
                        if dist(pos_phys, [bmax[0], mid_y]) <= tol {
                            return LiveCursor::ResizeEw;
                        }
                        if dist(pos_phys, bmax) <= tol {
                            return LiveCursor::ResizeNwSe;
                        }
                    }
                    _ => {}
                }
            }
            if self.doc.hit_test(pos_phys, 8.0).is_some() {
                return LiveCursor::Move;
            }
            return LiveCursor::Arrow;
        }
        if self.tool == Tool::Text {
            LiveCursor::Text
        } else {
            LiveCursor::Crosshair
        }
    }

    pub fn on_pointer_down(&mut self, pos_phys: [f32; 2]) {
        if !self.draw_active {
            return;
        }
        if self.text_draft.is_some() {
            let inside_draft = self.text_caret_view().is_some_and(|v| {
                pos_phys[0] >= v.min[0] - 4.0
                    && pos_phys[0] <= v.max[0] + 4.0
                    && pos_phys[1] >= v.min[1] - 4.0
                    && pos_phys[1] <= v.max[1] + 4.0
            });
            if !inside_draft {
                self.commit_text_draft();
            } else {
                return;
            }
        }

        let tol = 10.0;
        if self.tool == Tool::Select {
            if let Some(sel_idx) = self.doc.selected
                && let Some(item) = self.doc.items.get(sel_idx)
            {
                match item {
                    Annotation::Line { start, end, .. }
                    | Annotation::Arrow { start, end, .. } => {
                        if dist(pos_phys, *start) <= tol {
                            self.drag = Some(LiveDrag::ResizeEndpoint {
                                index: sel_idx,
                                is_start: true,
                                snapshotted: false,
                            });
                            self.dragging_now = true;
                            return;
                        }
                        if dist(pos_phys, *end) <= tol {
                            self.drag = Some(LiveDrag::ResizeEndpoint {
                                index: sel_idx,
                                is_start: false,
                                snapshotted: false,
                            });
                            self.dragging_now = true;
                            return;
                        }
                    }
                    Annotation::Text { font_size, .. } => {
                        let (bmin, bmax) = item.bounding_box();
                        let mid_y = (bmin[1] + bmax[1]) * 0.5;
                        if dist(pos_phys, [bmax[0], mid_y]) <= tol {
                            self.drag = Some(LiveDrag::ResizeTextWidth {
                                index: sel_idx,
                                snapshotted: false,
                            });
                            self.dragging_now = true;
                            return;
                        }
                        if dist(pos_phys, bmax) <= tol {
                            self.drag = Some(LiveDrag::ResizeText {
                                index: sel_idx,
                                start_y: pos_phys[1],
                                start_size: *font_size,
                                snapshotted: false,
                            });
                            self.dragging_now = true;
                            return;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(hit_idx) = self.doc.hit_test(pos_phys, 8.0) {
                self.doc.selected = Some(hit_idx);
                self.drag = Some(LiveDrag::MoveAnnotation {
                    index: hit_idx,
                    last_pos: pos_phys,
                    snapshotted: false,
                });
                self.dragging_now = true;
                self.dirty_chrome = true;
            } else if self.doc.selected.take().is_some() {
                self.dirty_chrome = true;
            }
            return;
        }

        match self.tool {
            Tool::Select | Tool::Blur => {}
            Tool::Text => {
                if let Some(hit_idx) = self.doc.hit_test(pos_phys, 8.0)
                    && matches!(self.doc.items.get(hit_idx), Some(Annotation::Text { .. }))
                {
                    self.open_text_draft_for_existing(hit_idx);
                } else {
                    self.open_new_text_draft_at(pos_phys);
                }
            }
            Tool::Step => {
                let number = self.doc.next_step_number();
                self.doc.push(Annotation::Step {
                    center: pos_phys,
                    number,
                    color: self.color,
                    radius: 15.0,
                });
                self.marks_visible = true;
                self.mark_all_dirty();
            }
            Tool::Pen => {
                self.marks_visible = true;
                self.drag = Some(LiveDrag::DrawAnnotation {
                    draft: Annotation::Pen {
                        points: vec![pos_phys],
                        color: self.color,
                        stroke: self.stroke,
                    },
                });
                self.dragging_now = true;
                self.mark_marks_dirty();
            }
            Tool::Highlighter => {
                self.marks_visible = true;
                self.drag = Some(LiveDrag::DrawAnnotation {
                    draft: Annotation::Highlighter {
                        points: vec![pos_phys],
                        style: self.highlight_style,
                        color: [
                            self.highlight_color[0],
                            self.highlight_color[1],
                            self.highlight_color[2],
                            self.highlighter_alpha,
                        ],
                        stroke: self.stroke,
                    },
                });
                self.dragging_now = true;
                self.mark_marks_dirty();
            }
            Tool::Line => {
                self.marks_visible = true;
                self.drag = Some(LiveDrag::DrawAnnotation {
                    draft: Annotation::Line {
                        start: pos_phys,
                        end: pos_phys,
                        color: self.color,
                        stroke: self.stroke,
                    },
                });
                self.dragging_now = true;
                self.mark_marks_dirty();
            }
            Tool::Arrow => {
                self.marks_visible = true;
                self.drag = Some(LiveDrag::DrawAnnotation {
                    draft: Annotation::Arrow {
                        start: pos_phys,
                        end: pos_phys,
                        color: self.color,
                        stroke: self.stroke,
                    },
                });
                self.dragging_now = true;
                self.mark_marks_dirty();
            }
            Tool::Rect => {
                self.marks_visible = true;
                self.drag = Some(LiveDrag::DrawAnnotation {
                    draft: Annotation::Rect {
                        min: pos_phys,
                        max: pos_phys,
                        color: self.color,
                        stroke: self.stroke,
                        fill: self.shape_fill_enabled.then_some(self.shape_fill_color),
                    },
                });
                self.dragging_now = true;
                self.mark_marks_dirty();
            }
            Tool::Ellipse => {
                self.marks_visible = true;
                self.drag = Some(LiveDrag::DrawAnnotation {
                    draft: Annotation::Ellipse {
                        min: pos_phys,
                        max: pos_phys,
                        color: self.color,
                        stroke: self.stroke,
                        fill: self.shape_fill_enabled.then_some(self.shape_fill_color),
                    },
                });
                self.dragging_now = true;
                self.mark_marks_dirty();
            }
        }
    }

    pub fn on_pointer_double_click(&mut self, pos_phys: [f32; 2]) {
        if !self.draw_active || self.tool != Tool::Select {
            return;
        }
        if let Some(idx) = self.doc.hit_test(pos_phys, 8.0)
            && matches!(self.doc.items.get(idx), Some(Annotation::Text { .. }))
        {
            self.drag = None;
            self.dragging_now = false;
            self.doc.selected = Some(idx);
            self.open_text_draft_for_existing(idx);
        }
    }

    pub fn on_pointer_move(&mut self, pos_phys: [f32; 2], shift: bool) {
        let Some(action) = self.drag.as_mut() else {
            return;
        };
        let sel = self.region;
        let mut marks_changed = false;
        let mut chrome_changed = false;
        match action {
            LiveDrag::MoveAnnotation {
                index,
                last_pos,
                snapshotted,
            } => {
                let dx = pos_phys[0] - last_pos[0];
                let dy = pos_phys[1] - last_pos[1];
                if dx.abs() > 0.1 || dy.abs() > 0.1 {
                    if !*snapshotted {
                        self.doc.snapshot();
                        *snapshotted = true;
                    }
                    if let Some(item) = self.doc.items.get_mut(*index) {
                        item.translate(dx, dy);
                        if let Annotation::Text { pos, .. } = item {
                            pos[0] = pos[0].clamp(
                                sel.x as f32 + 4.0,
                                (sel.right() as f32 - 48.0).max(sel.x as f32 + 4.0),
                            );
                            pos[1] = pos[1].clamp(
                                sel.y as f32 + 4.0,
                                (sel.bottom() as f32 - 20.0).max(sel.y as f32 + 4.0),
                            );
                        }
                    }
                    *last_pos = pos_phys;
                    marks_changed = true;
                    chrome_changed = true;
                }
            }
            LiveDrag::ResizeEndpoint {
                index,
                is_start,
                snapshotted,
            } => {
                if !*snapshotted {
                    self.doc.snapshot();
                    *snapshotted = true;
                }
                if let Some(
                    Annotation::Line { start, end, .. } | Annotation::Arrow { start, end, .. },
                ) = self.doc.items.get_mut(*index)
                {
                    if *is_start {
                        *start = if shift {
                            snap_endpoint(*end, pos_phys, false)
                        } else {
                            pos_phys
                        };
                    } else {
                        *end = if shift {
                            snap_endpoint(*start, pos_phys, false)
                        } else {
                            pos_phys
                        };
                    }
                    marks_changed = true;
                    chrome_changed = true;
                }
            }
            LiveDrag::ResizeText {
                index,
                start_y,
                start_size,
                snapshotted,
            } => {
                if !*snapshotted {
                    self.doc.snapshot();
                    *snapshotted = true;
                }
                let dy = pos_phys[1] - *start_y;
                let next = (*start_size + dy * 0.45).clamp(12.0, 96.0);
                if let Some(Annotation::Text { font_size, .. }) = self.doc.items.get_mut(*index) {
                    *font_size = next;
                    self.font_size = next;
                    marks_changed = true;
                    chrome_changed = true;
                }
            }
            LiveDrag::ResizeTextWidth { index, snapshotted } => {
                if !*snapshotted {
                    self.doc.snapshot();
                    *snapshotted = true;
                }
                if let Some(Annotation::Text {
                    pos,
                    max_width,
                    fixed_width,
                    font_size,
                    ..
                }) = self.doc.items.get_mut(*index)
                {
                    let pad = (*font_size * 0.34).clamp(5.0, 14.0);
                    let avail = (sel.right() as f32 - pos[0] - pad).max(48.0);
                    *max_width = (pos_phys[0] - pos[0] - pad).clamp(48.0, avail);
                    *fixed_width = true;
                    marks_changed = true;
                    chrome_changed = true;
                }
            }
            LiveDrag::DrawAnnotation { draft } => match draft {
                Annotation::Highlighter { points, style, .. }
                    if *style != HighlightStyle::Freehand =>
                {
                    points.truncate(1);
                    points.push(pos_phys);
                    marks_changed = true;
                }
                Annotation::Pen { points, .. } | Annotation::Highlighter { points, .. } => {
                    if points.last().is_none_or(|p| dist(*p, pos_phys) >= 2.0) {
                        points.push(pos_phys);
                        marks_changed = true;
                    }
                }
                Annotation::Line { start, end, .. } | Annotation::Arrow { start, end, .. } => {
                    *end = if shift {
                        snap_endpoint(*start, pos_phys, false)
                    } else {
                        pos_phys
                    };
                    marks_changed = true;
                }
                Annotation::Rect { min, max, .. } | Annotation::Ellipse { min, max, .. } => {
                    *max = if shift {
                        snap_endpoint(*min, pos_phys, true)
                    } else {
                        pos_phys
                    };
                    marks_changed = true;
                }
                _ => {}
            },
        }
        if marks_changed {
            if chrome_changed {
                self.mark_committed_dirty();
            } else {
                self.mark_marks_dirty();
            }
        }
        if chrome_changed {
            self.dirty_chrome = true;
        }
    }

    pub fn on_pointer_up(&mut self) {
        self.dragging_now = false;
        let Some(action) = self.drag.take() else {
            return;
        };
        if let LiveDrag::DrawAnnotation { draft } = action {
            let valid = match &draft {
                Annotation::Line { start, end, .. } | Annotation::Arrow { start, end, .. } => {
                    dist(*start, *end) >= 4.0
                }
                Annotation::Rect { min, max, .. } | Annotation::Ellipse { min, max, .. } => {
                    (min[0] - max[0]).abs() >= 4.0 && (min[1] - max[1]).abs() >= 4.0
                }
                _ => true,
            };
            if valid {
                self.doc.push(draft);
                // Keep newly drawn marks free of lingering selection boxes unless
                // the user explicitly switches to Select.
                if self.tool != Tool::Select {
                    self.doc.selected = None;
                }
            }
            self.mark_all_dirty();
        } else {
            self.mark_all_dirty();
        }
    }

    pub fn on_wheel(&mut self, delta_steps: f32) {
        if delta_steps.abs() < 0.01 {
            return;
        }
        let step = if delta_steps > 0.0 { 1.0 } else { -1.0 };
        if let Some(d) = &mut self.text_draft {
            d.font_size = (d.font_size + step * 2.0).clamp(12.0, 96.0);
            self.font_size = d.font_size;
            self.mark_all_dirty();
        } else if let Some(idx) = self.doc.selected
            && let Some(item) = self.doc.items.get_mut(idx)
            && item.adjust_size(step)
        {
            self.mark_all_dirty();
        } else if self.tool.uses_font_size() {
            self.font_size = (self.font_size + step * 2.0).clamp(12.0, 96.0);
        } else {
            self.stroke = (self.stroke + step).clamp(1.0, 24.0);
        }
    }

    pub fn on_char(&mut self, ch: char) -> bool {
        if let Some(d) = &mut self.text_draft
            && ch >= ' '
            && ch != '\x7f'
        {
            d.text.push(ch);
            self.mark_all_dirty();
            return true;
        }
        false
    }

    pub fn paste_text(&mut self, text: &str) -> bool {
        let Some(d) = &mut self.text_draft else {
            return false;
        };
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        if normalized.is_empty() {
            return false;
        }
        d.text.push_str(&normalized);
        self.mark_all_dirty();
        true
    }

    pub fn on_key_down(&mut self, key: LiveKey, ctrl: bool, shift: bool) -> bool {
        match key {
            LiveKey::Escape => {
                if self.text_draft.is_some() {
                    self.commit_text_draft();
                } else if self.doc.selected.is_some() {
                    self.doc.selected = None;
                    self.dirty_chrome = true;
                } else if self.draw_active {
                    self.set_interact_mode();
                }
                true
            }
            LiveKey::Enter => {
                if let Some(d) = &mut self.text_draft {
                    if ctrl {
                        self.commit_text_draft();
                    } else {
                        d.text.push('\n');
                        self.mark_all_dirty();
                    }
                    true
                } else {
                    false
                }
            }
            LiveKey::Backspace => {
                if let Some(d) = &mut self.text_draft {
                    if d.text.pop().is_some() {
                        self.mark_all_dirty();
                    }
                    true
                } else {
                    self.delete_selected()
                }
            }
            LiveKey::Delete => {
                if self.text_draft.is_none() {
                    self.delete_selected()
                } else {
                    false
                }
            }
            LiveKey::Char(ch) => {
                let lower = ch.to_ascii_lowercase();
                if ctrl {
                    if self.text_draft.is_some() {
                        match lower {
                            'v' => {
                                if let Ok(mut cb) = arboard::Clipboard::new()
                                    && let Ok(text) = cb.get_text()
                                {
                                    return self.paste_text(&text);
                                }
                                false
                            }
                            '=' | '+' => {
                                if let Some(d) = &mut self.text_draft {
                                    d.font_size = (d.font_size + 2.0).clamp(12.0, 96.0);
                                    self.font_size = d.font_size;
                                    self.mark_all_dirty();
                                    return true;
                                }
                                false
                            }
                            '-' => {
                                if let Some(d) = &mut self.text_draft {
                                    d.font_size = (d.font_size - 2.0).clamp(12.0, 96.0);
                                    self.font_size = d.font_size;
                                    self.mark_all_dirty();
                                    return true;
                                }
                                false
                            }
                            _ => false,
                        }
                    } else {
                        match lower {
                            'z' => {
                                if shift {
                                    self.redo()
                                } else {
                                    self.undo()
                                }
                            }
                            'y' => self.redo(),
                            _ => false,
                        }
                    }
                } else if self.text_draft.is_none() {
                    let next = match lower {
                        'v' => Some(Tool::Select),
                        'p' => Some(Tool::Pen),
                        'l' => Some(Tool::Line),
                        'a' => Some(Tool::Arrow),
                        'r' => Some(Tool::Rect),
                        'o' => Some(Tool::Ellipse),
                        'h' => Some(Tool::Highlighter),
                        't' => Some(Tool::Text),
                        'n' => Some(Tool::Step),
                        _ => None,
                    };
                    if let Some(t) = next {
                        self.set_tool(t);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
        }
    }
}

#[cfg(windows)]
mod host {
    use super::{LiveAnnotationState, LiveCursor, LiveKey};
    use crate::render::{
        FontCache, render_annotations_into_pixmap, render_live_chrome_into_pixmap,
        rgba_premul_to_bgra_into,
    };
    use anyhow::{Context, Result};
    use std::{
        ffi::c_void,
        ptr,
        sync::{
            Arc, Mutex, OnceLock,
            atomic::{AtomicBool, AtomicIsize, Ordering},
            mpsc,
        },
        thread::{self, JoinHandle},
        time::Instant,
    };
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
        Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
            CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
            HBITMAP, HDC, HGDIOBJ, ReleaseDC, SelectObject,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{
                GetKeyState, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, ReleaseCapture,
                SetCapture, SetFocus, UnregisterHotKey, VK_BACK, VK_CONTROL, VK_DELETE, VK_ESCAPE,
                VK_RETURN, VK_SHIFT,
            },
            WindowsAndMessaging::{
                CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
                FindWindowW, GetMessageW, HWND_TOPMOST, IDC_ARROW, IDC_CROSS, IDC_IBEAM,
                IDC_SIZEALL, IDC_SIZEWE, IDC_SIZENWSE, LoadCursorW, MSG, PostMessageW,
                PostQuitMessage, RegisterClassW, SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOSIZE, SetCursor, SetForegroundWindow, SetTimer, SetWindowDisplayAffinity,
                SetWindowPos, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow,
                WDA_EXCLUDEFROMCAPTURE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE,
                WM_DESTROY, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
                WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR, WM_SHOWWINDOW, WM_TIMER, WM_USER,
                WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    };

    const MARKS_CLASS: &str = "ShutterpaneLiveMarksClass";
    const MARKS_TITLE: &str = "Shutterpane Live Marks";
    const CATCHER_CLASS: &str = "ShutterpaneLiveDrawClass";
    const CATCHER_TITLE: &str = "Shutterpane Live Draw";
    const HUD_TITLE: &str = "Shutterpane HUD";

    const WM_APP_SYNC: u32 = WM_USER + 10;
    const WM_APP_HIDE: u32 = WM_USER + 11;
    const HOTKEY_TOGGLE_DRAW: i32 = 201;
    const HOTKEY_CLEAR_ALL: i32 = 202;
    const HOTKEY_TOGGLE_MUTE: i32 = 3;
    const DRAG_FLUSH_TIMER: usize = 1;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    struct DibSurface {
        dc: HDC,
        bmp: HBITMAP,
        prev: HGDIOBJ,
        bits: *mut u8,
        width: u32,
        height: u32,
    }

    impl DibSurface {
        fn new(width: u32, height: u32) -> Option<Self> {
            let screen_dc = unsafe { GetDC(ptr::null_mut()) };
            if screen_dc.is_null() {
                return None;
            }
            let dc = unsafe { CreateCompatibleDC(screen_dc) };
            if dc.is_null() {
                unsafe { ReleaseDC(ptr::null_mut(), screen_dc) };
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32), // Top-down scanlines.
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = ptr::null_mut();
            let bmp = unsafe {
                CreateDIBSection(screen_dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0)
            };
            unsafe { ReleaseDC(ptr::null_mut(), screen_dc) };
            if bmp.is_null() || bits.is_null() {
                unsafe { DeleteDC(dc) };
                return None;
            }
            let prev = unsafe { SelectObject(dc, bmp) };
            Some(Self {
                dc,
                bmp,
                prev,
                bits: bits as *mut u8,
                width,
                height,
            })
        }

        fn present_from_rgba(&mut self, hwnd: HWND, x: i32, y: i32, rgba: &[u8]) {
            let expected = (self.width as usize) * (self.height as usize) * 4;
            if rgba.len() != expected {
                return;
            }
            unsafe {
                let dst_slice = std::slice::from_raw_parts_mut(self.bits, expected);
                rgba_premul_to_bgra_into(rgba, dst_slice);
                let screen_dc = GetDC(ptr::null_mut());
                let dst = POINT { x, y };
                let sz = SIZE {
                    cx: self.width as i32,
                    cy: self.height as i32,
                };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                UpdateLayeredWindow(
                    hwnd,
                    screen_dc,
                    &dst,
                    &sz,
                    self.dc,
                    &src,
                    0,
                    &blend,
                    ULW_ALPHA,
                );
                if !screen_dc.is_null() {
                    ReleaseDC(ptr::null_mut(), screen_dc);
                }
            }
        }
    }

    impl Drop for DibSurface {
        fn drop(&mut self) {
            unsafe {
                if !self.dc.is_null() && !self.prev.is_null() {
                    SelectObject(self.dc, self.prev);
                }
                if !self.bmp.is_null() {
                    DeleteObject(self.bmp);
                }
                if !self.dc.is_null() {
                    DeleteDC(self.dc);
                }
            }
        }
    }

    struct HostRuntime {
        state: Arc<Mutex<LiveAnnotationState>>,
        fonts: FontCache,
        egui_ctx: egui::Context,
        marks_hwnd: HWND,
        catcher_hwnd: HWND,
        marks_surface: Option<DibSurface>,
        chrome_surface: Option<DibSurface>,
        committed_pixmap: Option<resvg::tiny_skia::Pixmap>,
        scratch_pixmap: Option<resvg::tiny_skia::Pixmap>,
        chrome_pixmap: Option<resvg::tiny_skia::Pixmap>,
        committed_ver: u64,
        committed_visible: bool,
        last_marks_blit: Option<Instant>,
        catcher_shown: bool,
        stopped: bool,
        pending_high_surrogate: Option<u16>,
        mute_toggle_pending: Arc<AtomicBool>,
    }

    static HOST_PTR: OnceLock<Mutex<Option<usize>>> = OnceLock::new();

    fn with_runtime<R>(f: impl FnOnce(&mut HostRuntime) -> R) -> Option<R> {
        let cell = HOST_PTR.get()?;
        let guard = cell.lock().ok()?;
        let ptr = (*guard)? as *mut HostRuntime;
        Some(unsafe { f(&mut *ptr) })
    }

    fn keep_hud_on_top() {
        let hud_w = wide(HUD_TITLE);
        unsafe {
            let hud = FindWindowW(ptr::null(), hud_w.as_ptr());
            if !hud.is_null() {
                SetWindowPos(
                    hud,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    fn key_down(vk: i32) -> bool {
        unsafe { (GetKeyState(vk) as u16 & 0x8000) != 0 }
    }

    fn client_to_phys(state: &LiveAnnotationState, lparam: LPARAM) -> [f32; 2] {
        let x = (lparam as u16) as i16 as i32;
        let y = ((lparam >> 16) as u16) as i16 as i32;
        [(state.region.x + x) as f32, (state.region.y + y) as f32]
    }

    fn set_cursor(cursor: LiveCursor) {
        let id = match cursor {
            LiveCursor::Arrow => IDC_ARROW,
            LiveCursor::Crosshair => IDC_CROSS,
            LiveCursor::Text => IDC_IBEAM,
            LiveCursor::Move => IDC_SIZEALL,
            LiveCursor::ResizeNwSe => IDC_SIZENWSE,
            LiveCursor::ResizeEw => IDC_SIZEWE,
        };
        unsafe {
            let h = LoadCursorW(ptr::null_mut(), id);
            if !h.is_null() {
                SetCursor(h);
            }
        }
    }

    fn sync_windows(rt: &mut HostRuntime, force_flush: bool) {
        if rt.stopped {
            unsafe {
                ShowWindow(rt.catcher_hwnd, SW_HIDE);
                ShowWindow(rt.marks_hwnd, SW_HIDE);
            }
            rt.catcher_shown = false;
            return;
        }
        let now = Instant::now();
        let (
            region,
            draw_active,
            marks_visible,
            committed_ver,
            need_marks,
            need_committed,
            need_chrome,
            committed_items,
            draft_item,
            selected_copy,
            caret_view,
        ) = {
            let mut st = rt.state.lock().expect("live annotation lock");
            let throttle_ok = force_flush
                || !st.dragging_now
                || rt
                    .last_marks_blit
                    .is_none_or(|prev| now.duration_since(prev).as_millis() >= 16);
            let do_marks = st.dirty_marks && throttle_ok;
            let do_committed = do_marks
                && (st.committed_version != rt.committed_ver
                    || st.marks_visible != rt.committed_visible
                    || rt.committed_pixmap.is_none());
            let do_chrome = st.dirty_chrome || (st.draw_active != rt.catcher_shown);
            let committed = if do_committed && st.marks_visible {
                st.committed_render_items()
            } else {
                Vec::new()
            };
            let draft = if do_marks && st.marks_visible {
                st.active_draft_item()
            } else {
                None
            };
            if do_marks {
                st.dirty_marks = false;
            }
            let sel = if do_chrome {
                st.selected_item().cloned()
            } else {
                None
            };
            let caret = if do_chrome {
                st.text_caret_view()
            } else {
                None
            };
            if do_chrome {
                st.dirty_chrome = false;
            }
            (
                st.region,
                st.draw_active,
                st.marks_visible,
                st.committed_version,
                do_marks,
                do_committed,
                do_chrome,
                committed,
                draft,
                sel,
                caret,
            )
        };

        if need_committed
            && let Some(cp) = rt.committed_pixmap.as_mut()
        {
            cp.data_mut().fill(0);
            if marks_visible && !committed_items.is_empty() {
                let mut pm = cp.as_mut();
                render_annotations_into_pixmap(&mut pm, region, &committed_items, &rt.fonts);
            }
            rt.committed_ver = committed_ver;
            rt.committed_visible = marks_visible;
        }

        if need_marks
            && let Some(surface) = rt.marks_surface.as_mut()
        {
            if let Some(draft) = draft_item.as_ref()
                && let (Some(cp), Some(sp)) = (rt.committed_pixmap.as_ref(), rt.scratch_pixmap.as_mut())
            {
                sp.data_mut().copy_from_slice(cp.data());
                {
                    let mut pm = sp.as_mut();
                    render_annotations_into_pixmap(&mut pm, region, std::slice::from_ref(draft), &rt.fonts);
                }
                surface.present_from_rgba(rt.marks_hwnd, region.x, region.y, sp.data());
                rt.last_marks_blit = Some(now);
            } else if let Some(cp) = rt.committed_pixmap.as_ref() {
                surface.present_from_rgba(rt.marks_hwnd, region.x, region.y, cp.data());
                rt.last_marks_blit = Some(now);
            }
        }

        if need_chrome {
            if draw_active {
                if let (Some(cp), Some(surface)) = (rt.chrome_pixmap.as_mut(), rt.chrome_surface.as_mut()) {
                    {
                        let mut pm = cp.as_mut();
                        render_live_chrome_into_pixmap(
                            &mut pm,
                            region,
                            true,
                            selected_copy.as_ref(),
                            caret_view.as_ref(),
                        );
                    }
                    surface.present_from_rgba(rt.catcher_hwnd, region.x, region.y, cp.data());
                }
                if !rt.catcher_shown {
                    unsafe {
                        ShowWindow(rt.catcher_hwnd, SW_SHOW);
                        SetWindowPos(
                            rt.catcher_hwnd,
                            HWND_TOPMOST,
                            region.x,
                            region.y,
                            region.width as i32,
                            region.height as i32,
                            SWP_NOACTIVATE,
                        );
                        SetForegroundWindow(rt.catcher_hwnd);
                        SetFocus(rt.catcher_hwnd);
                    }
                    rt.catcher_shown = true;
                    keep_hud_on_top();
                }
            } else if rt.catcher_shown {
                unsafe {
                    ReleaseCapture();
                    ShowWindow(rt.catcher_hwnd, SW_HIDE);
                }
                rt.catcher_shown = false;
            }
        }
    }

    unsafe extern "system" fn marks_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_APP_SYNC => {
                with_runtime(|rt| sync_windows(rt, true));
                0
            }
            WM_APP_HIDE => {
                with_runtime(|rt| {
                    rt.stopped = true;
                    sync_windows(rt, true);
                });
                0
            }
            WM_TIMER if wparam == DRAG_FLUSH_TIMER => {
                with_runtime(|rt| sync_windows(rt, false));
                0
            }
            WM_HOTKEY => {
                let id = wparam as i32;
                let changed = with_runtime(|rt| {
                    if rt.stopped {
                        return false;
                    }
                    if id == HOTKEY_TOGGLE_MUTE {
                        rt.mute_toggle_pending.store(true, Ordering::Release);
                        rt.egui_ctx.request_repaint();
                        return true;
                    }
                    {
                        let mut st = rt.state.lock().expect("live annotation lock");
                        match id {
                            HOTKEY_TOGGLE_DRAW => st.toggle_draw_mode(),
                            HOTKEY_CLEAR_ALL => st.clear_all(),
                            _ => return false,
                        }
                    }
                    sync_windows(rt, true);
                    rt.egui_ctx.request_repaint();
                    true
                });
                if changed == Some(true) {
                    return 0;
                }
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
            WM_CLOSE => {
                with_runtime(|rt| {
                    rt.stopped = true;
                    unsafe {
                        ShowWindow(rt.catcher_hwnd, SW_HIDE);
                        ShowWindow(rt.marks_hwnd, SW_HIDE);
                    }
                });
                unsafe { DestroyWindow(hwnd) };
                0
            }
            WM_DESTROY => {
                unsafe {
                    UnregisterHotKey(hwnd, HOTKEY_TOGGLE_DRAW);
                    UnregisterHotKey(hwnd, HOTKEY_CLEAR_ALL);
                    UnregisterHotKey(hwnd, HOTKEY_TOGGLE_MUTE);
                    PostQuitMessage(0);
                }
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    unsafe extern "system" fn catcher_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_SETCURSOR => {
                let cursor = with_runtime(|rt| {
                    let st = rt.state.lock().expect("live annotation lock");
                    let mut pt = POINT::default();
                    unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
                    }
                    st.cursor_at([pt.x as f32, pt.y as f32])
                });
                if let Some(c) = cursor {
                    set_cursor(c);
                    return 1;
                }
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
            WM_SHOWWINDOW | WM_ACTIVATE => {
                keep_hud_on_top();
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
            WM_LBUTTONDOWN => {
                unsafe {
                    SetCapture(hwnd);
                    SetFocus(hwnd);
                }
                with_runtime(|rt| {
                    {
                        let mut st = rt.state.lock().expect("live annotation lock");
                        let p = client_to_phys(&st, lparam);
                        st.on_pointer_down(p);
                    }
                    sync_windows(rt, true);
                    rt.egui_ctx.request_repaint();
                });
                keep_hud_on_top();
                0
            }
            WM_LBUTTONDBLCLK => {
                with_runtime(|rt| {
                    {
                        let mut st = rt.state.lock().expect("live annotation lock");
                        let p = client_to_phys(&st, lparam);
                        st.on_pointer_double_click(p);
                    }
                    sync_windows(rt, true);
                    rt.egui_ctx.request_repaint();
                });
                0
            }
            WM_MOUSEMOVE => {
                with_runtime(|rt| {
                    let shift = key_down(VK_SHIFT as i32);
                    let active_drag = {
                        let mut st = rt.state.lock().expect("live annotation lock");
                        let p = client_to_phys(&st, lparam);
                        st.on_pointer_move(p, shift);
                        st.dragging_now
                    };
                    if active_drag {
                        sync_windows(rt, false);
                    }
                });
                0
            }
            WM_LBUTTONUP => {
                unsafe { ReleaseCapture() };
                with_runtime(|rt| {
                    {
                        let mut st = rt.state.lock().expect("live annotation lock");
                        st.on_pointer_up();
                    }
                    sync_windows(rt, true);
                    rt.egui_ctx.request_repaint();
                });
                0
            }
            WM_CAPTURECHANGED => {
                with_runtime(|rt| {
                    let was_dragging = {
                        let mut st = rt.state.lock().expect("live annotation lock");
                        if st.dragging_now {
                            st.on_pointer_up();
                            true
                        } else {
                            false
                        }
                    };
                    if was_dragging {
                        sync_windows(rt, true);
                        rt.egui_ctx.request_repaint();
                    }
                });
                0
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) as u16) as i16 as f32 / 120.0;
                with_runtime(|rt| {
                    {
                        let mut st = rt.state.lock().expect("live annotation lock");
                        st.on_wheel(delta);
                    }
                    sync_windows(rt, true);
                    rt.egui_ctx.request_repaint();
                });
                0
            }
            WM_KEYDOWN => {
                let vk = wparam as u16;
                let ctrl = key_down(VK_CONTROL as i32);
                let shift = key_down(VK_SHIFT as i32);
                let mapped = match vk {
                    VK_ESCAPE => Some(LiveKey::Escape),
                    VK_RETURN => Some(LiveKey::Enter),
                    VK_BACK => Some(LiveKey::Backspace),
                    VK_DELETE => Some(LiveKey::Delete),
                    0x41..=0x5A => Some(LiveKey::Char((vk as u8) as char)),
                    0xBB => Some(LiveKey::Char('=')),
                    0xBD => Some(LiveKey::Char('-')),
                    _ => None,
                };
                if let Some(key) = mapped {
                    let handled = with_runtime(|rt| {
                        let did = rt
                            .state
                            .lock()
                            .expect("live annotation lock")
                            .on_key_down(key, ctrl, shift);
                        if did {
                            sync_windows(rt, true);
                            rt.egui_ctx.request_repaint();
                        }
                        did
                    });
                    if handled == Some(true) {
                        return 0;
                    }
                }
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
            WM_CHAR => {
                let unit = (wparam & 0xFFFF) as u16;
                with_runtime(|rt| {
                    let ch = if (0xD800..=0xDBFF).contains(&unit) {
                        rt.pending_high_surrogate = Some(unit);
                        None
                    } else if (0xDC00..=0xDFFF).contains(&unit) {
                        rt.pending_high_surrogate.take().and_then(|hi| {
                            let code = 0x10000
                                + (((hi - 0xD800) as u32) << 10)
                                + ((unit - 0xDC00) as u32);
                            char::from_u32(code)
                        })
                    } else {
                        rt.pending_high_surrogate = None;
                        char::from_u32(unit as u32)
                    };
                    if let Some(c) = ch {
                        let did = rt.state.lock().expect("live annotation lock").on_char(c);
                        if did {
                            sync_windows(rt, true);
                            rt.egui_ctx.request_repaint();
                        }
                    }
                });
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    pub struct LiveOverlayHost {
        marks_hwnd: Arc<AtomicIsize>,
        stopped: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl LiveOverlayHost {
        pub fn start(
            state: Arc<Mutex<LiveAnnotationState>>,
            fonts: FontCache,
            egui_ctx: egui::Context,
            has_mic: bool,
            mute_toggle_pending: Arc<AtomicBool>,
        ) -> Result<Self> {
            let marks_hwnd_slot = Arc::new(AtomicIsize::new(0));
            let stopped = Arc::new(AtomicBool::new(false));
            let slot_clone = Arc::clone(&marks_hwnd_slot);
            let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<()>>(1);

            let thread = thread::Builder::new()
                .name("shutterpane-live-overlay".into())
                .spawn(move || {
                    let region = state.lock().expect("live annotation lock").region;
                    let init = (|| -> Result<(HWND, HWND)> {
                        let hinst = unsafe { GetModuleHandleW(ptr::null()) };
                        let marks_cls = wide(MARKS_CLASS);
                        let catcher_cls = wide(CATCHER_CLASS);
                        let marks_title = wide(MARKS_TITLE);
                        let catcher_title = wide(CATCHER_TITLE);

                        unsafe {
                            let wc_marks = WNDCLASSW {
                                lpfnWndProc: Some(marks_wnd_proc),
                                hInstance: hinst,
                                lpszClassName: marks_cls.as_ptr(),
                                ..core::mem::zeroed()
                            };
                            RegisterClassW(&wc_marks);
                            let wc_catcher = WNDCLASSW {
                                style: CS_DBLCLKS,
                                lpfnWndProc: Some(catcher_wnd_proc),
                                hInstance: hinst,
                                lpszClassName: catcher_cls.as_ptr(),
                                ..core::mem::zeroed()
                            };
                            RegisterClassW(&wc_catcher);

                            // Click-through marks layer: NO WDA_EXCLUDEFROMCAPTURE so gdigrab records it.
                            let marks_hwnd = CreateWindowExW(
                                WS_EX_LAYERED
                                    | WS_EX_TRANSPARENT
                                    | WS_EX_NOACTIVATE
                                    | WS_EX_TOPMOST
                                    | WS_EX_TOOLWINDOW,
                                marks_cls.as_ptr(),
                                marks_title.as_ptr(),
                                WS_POPUP,
                                region.x,
                                region.y,
                                region.width as i32,
                                region.height as i32,
                                ptr::null_mut(),
                                ptr::null_mut(),
                                hinst,
                                ptr::null(),
                            );
                            anyhow::ensure!(!marks_hwnd.is_null(), "Create live marks window");

                            // Input catcher & draw-mode chrome: excluded from capture.
                            let catcher_hwnd = CreateWindowExW(
                                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                                catcher_cls.as_ptr(),
                                catcher_title.as_ptr(),
                                WS_POPUP,
                                region.x,
                                region.y,
                                region.width as i32,
                                region.height as i32,
                                ptr::null_mut(),
                                ptr::null_mut(),
                                hinst,
                                ptr::null(),
                            );
                            if catcher_hwnd.is_null() {
                                DestroyWindow(marks_hwnd);
                                anyhow::bail!("Create live draw catcher window");
                            }
                            SetWindowDisplayAffinity(catcher_hwnd, WDA_EXCLUDEFROMCAPTURE);

                            RegisterHotKey(
                                marks_hwnd,
                                HOTKEY_TOGGLE_DRAW,
                                MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                                b'D' as u32,
                            );
                            RegisterHotKey(
                                marks_hwnd,
                                HOTKEY_CLEAR_ALL,
                                MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                                b'X' as u32,
                            );
                            if has_mic {
                                RegisterHotKey(
                                    marks_hwnd,
                                    HOTKEY_TOGGLE_MUTE,
                                    MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                                    b'M' as u32,
                                );
                            }

                            ShowWindow(marks_hwnd, SW_SHOW);
                            SetWindowPos(
                                marks_hwnd,
                                HWND_TOPMOST,
                                region.x,
                                region.y,
                                region.width as i32,
                                region.height as i32,
                                SWP_NOACTIVATE,
                            );
                            SetTimer(marks_hwnd, DRAG_FLUSH_TIMER, 16, None);
                            Ok((marks_hwnd, catcher_hwnd))
                        }
                    })();

                    let (marks_hwnd, catcher_hwnd) = match init {
                        Ok(pair) => pair,
                        Err(err) => {
                            let _ = ready_tx.send(Err(err));
                            return;
                        }
                    };

                    let mut runtime = Box::new(HostRuntime {
                        state,
                        fonts,
                        egui_ctx,
                        marks_hwnd,
                        catcher_hwnd,
                        marks_surface: DibSurface::new(region.width, region.height),
                        chrome_surface: DibSurface::new(region.width, region.height),
                        committed_pixmap: resvg::tiny_skia::Pixmap::new(region.width, region.height),
                        scratch_pixmap: resvg::tiny_skia::Pixmap::new(region.width, region.height),
                        chrome_pixmap: resvg::tiny_skia::Pixmap::new(region.width, region.height),
                        committed_ver: u64::MAX,
                        committed_visible: false,
                        last_marks_blit: None,
                        catcher_shown: false,
                        stopped: false,
                        pending_high_surrogate: None,
                        mute_toggle_pending,
                    });
                    let cell = HOST_PTR.get_or_init(|| Mutex::new(None));
                    *cell.lock().expect("host ptr lock") =
                        Some((&mut *runtime as *mut HostRuntime) as usize);
                    slot_clone.store(marks_hwnd as isize, Ordering::Release);
                    sync_windows(&mut runtime, true);
                    let _ = ready_tx.send(Ok(()));

                    let mut msg: MSG = unsafe { core::mem::zeroed() };
                    loop {
                        let status = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
                        if status <= 0 {
                            break;
                        }
                        unsafe {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }

                    *cell.lock().expect("host ptr lock") = None;
                    unsafe {
                        DestroyWindow(catcher_hwnd);
                    }
                    slot_clone.store(0, Ordering::Release);
                })
                .context("Spawn live annotation overlay thread")?;

            ready_rx
                .recv()
                .unwrap_or_else(|_| anyhow::bail!("Live overlay thread exited unexpectedly"))?;

            Ok(Self {
                marks_hwnd: marks_hwnd_slot,
                stopped,
                thread: Some(thread),
            })
        }

        pub fn notify_update(&self) {
            if self.stopped.load(Ordering::Acquire) {
                return;
            }
            let hwnd = self.marks_hwnd.load(Ordering::Acquire);
            if hwnd != 0 {
                unsafe {
                    PostMessageW(hwnd as HWND, WM_APP_SYNC, 0, 0);
                }
            }
        }

        pub fn hide_and_stop(&self) {
            if self.stopped.swap(true, Ordering::AcqRel) {
                return;
            }
            let hwnd = self.marks_hwnd.load(Ordering::Acquire);
            if hwnd != 0 {
                unsafe {
                    PostMessageW(hwnd as HWND, WM_APP_HIDE, 0, 0);
                }
            }
        }
    }

    impl Drop for LiveOverlayHost {
        fn drop(&mut self) {
            self.hide_and_stop();
            let hwnd = self.marks_hwnd.load(Ordering::Acquire);
            if hwnd != 0 {
                unsafe {
                    PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0);
                }
            }
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}

#[cfg(not(windows))]
mod host {
    use super::LiveAnnotationState;
    use crate::render::FontCache;
    use anyhow::Result;
    use std::sync::{Arc, Mutex, atomic::AtomicBool};

    pub struct LiveOverlayHost;

    impl LiveOverlayHost {
        pub fn start(
            _state: Arc<Mutex<LiveAnnotationState>>,
            _fonts: FontCache,
            _egui_ctx: egui::Context,
            _has_mic: bool,
            _mute_toggle_pending: Arc<AtomicBool>,
        ) -> Result<Self> {
            Ok(Self)
        }

        pub fn notify_update(&self) {}

        pub fn hide_and_stop(&self) {}
    }
}

pub use host::LiveOverlayHost;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_draw_lifecycle_undo_clear_text_and_escape_cascade() {
        let region = SelectionRect {
            x: 100,
            y: 50,
            width: 800,
            height: 600,
        };
        let mut st = LiveAnnotationState::new(region, &AppSettings::default());
        assert!(!st.draw_active);

        // Activate Arrow tool and draw a shifted 45-degree arrow.
        st.set_tool(Tool::Arrow);
        assert!(st.draw_active);
        st.on_pointer_down([200.0, 200.0]);
        st.on_pointer_move([320.0, 230.0], true);
        st.on_pointer_up();
        assert_eq!(st.doc.items.len(), 1);
        if let Annotation::Arrow { start, end, .. } = &st.doc.items[0] {
            assert_eq!(*start, [200.0, 200.0]);
            // Snapped to horizontal 0 degrees because atan2(30, 120) < 22.5 deg.
            assert!((end[1] - 200.0).abs() < 0.5);
        } else {
            panic!("expected arrow");
        }

        // Undo removes arrow, redo restores it.
        assert!(st.undo());
        assert!(st.doc.items.is_empty());
        assert!(st.redo());
        assert_eq!(st.doc.items.len(), 1);

        // Clear all is undoable.
        st.clear_all();
        assert!(st.doc.items.is_empty());
        assert!(st.undo());
        assert_eq!(st.doc.items.len(), 1);

        // Text draft accepts typing, newline, paste, and commits on Escape.
        st.on_key_down(LiveKey::Char('t'), false, false);
        assert_eq!(st.tool, Tool::Text);
        st.on_pointer_down([300.0, 300.0]);
        assert!(st.text_draft.is_some());
        for ch in "Hello".chars() {
            assert!(st.on_char(ch));
        }
        assert!(st.on_key_down(LiveKey::Enter, false, false));
        assert!(st.paste_text("World"));
        assert_eq!(st.render_items().len(), 2);

        // First Escape commits text draft, staying in Draw mode.
        st.on_key_down(LiveKey::Escape, false, false);
        assert!(st.text_draft.is_none());
        assert!(st.draw_active);
        assert_eq!(st.doc.items.len(), 2);
        if let Annotation::Text { content, .. } = &st.doc.items[1] {
            assert_eq!(content, "Hello\nWorld");
        } else {
            panic!("expected text annotation");
        }

        // Second Escape clears selection, third exits Draw mode back to Interact.
        st.on_key_down(LiveKey::Escape, false, false);
        assert!(st.doc.selected.is_none());
        assert!(st.draw_active);
        st.on_key_down(LiveKey::Escape, false, false);
        assert!(!st.draw_active);
        // Marks remain visible after exiting Draw mode.
        assert!(st.marks_visible);
        assert_eq!(st.doc.items.len(), 2);
    }

    #[test]
    fn live_blur_tool_falls_back_to_arrow() {
        let region = SelectionRect {
            x: 0,
            y: 0,
            width: 640,
            height: 480,
        };
        let mut st = LiveAnnotationState::new(region, &AppSettings::default());
        st.set_tool(Tool::Blur);
        assert_eq!(st.tool, Tool::Arrow);
    }
}
