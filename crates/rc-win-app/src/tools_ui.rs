//! Standalone Tools Window UI (File Transfer W2, Remote Terminal W3, Port Forward W4).

use rc_tools::{FileEntry, PortMapRuleSnapshot, PortMapStatus, TransferDirection, TransferItem, TransferStatus};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::ID2D1HwndRenderTarget;

use crate::fluent_ui::{
    d2d_rect, draw_card_surface, draw_subtle_scrollbar, draw_text, fill_rect, fill_rounded,
    make_brush, rgb, rgba, stroke_rounded, EditSlot, FluentD2DRenderer, HitRegion, Palette,
};
use crate::session_shell::ThemeMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolTab {
    Files,
    Terminal,
    PortForward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolsHitRegion {
    BtnWinMin,
    BtnWinMax,
    BtnWinClose,
    TabFiles,
    TabTerminal,
    TabPortForward,
    Reconnect,
    // Files
    FilesLocalUp,
    FilesLocalRefresh,
    FilesLocalDropdown,
    FilesLocalGo,
    FilesLocalQuick(usize),
    FilesLocalRow(usize),
    FilesUploadSelected,
    FilesRemoteUp,
    FilesRemoteRefresh,
    FilesRemoteDropdown,
    FilesRemoteGo,
    FilesRemoteQuick(usize),
    FilesRemoteRow(usize),
    FilesDownloadSelected,
    FilesRemoteDelete,
    FilesCancelTransfer(u64),
    FilesClearFinished,
    // Terminal
    TermNewSession,
    TermSelectSession(usize),
    TermCloseSession(usize),
    TermFontSmaller,
    TermFontLarger,
    TermUnlockSubmit,
    // PortForward
    PortAddRule,
    PortToggleRule(u64),
    PortDeleteRule(u64),
}

#[derive(Debug, Clone, Copy)]
pub struct ToolsHitZone {
    pub id: ToolsHitRegion,
    pub rect: D2D_RECT_F,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ToolsEditSlots {
    pub local_path: Option<EditSlot>,
    pub remote_path: Option<EditSlot>,
    pub port_name: Option<EditSlot>,
    pub port_local: Option<EditSlot>,
    pub port_target_addr: Option<EditSlot>,
    pub port_target_port: Option<EditSlot>,
    pub term_unlock_pass: Option<EditSlot>,
    pub term_hit_rect: Option<D2D_RECT_F>,
    pub term_cell_size: (f32, f32),
}

/// Terminal screen buffer supporting normal scrollback and alternate screen (`vim`/`less`).
#[derive(Debug, Clone)]
pub struct TerminalScreen {
    lines: Vec<Vec<char>>,
    col: usize,
    alt_screen: bool,
    alt_row: usize,
    viewport_rows: usize,
    saved_main_lines: Vec<Vec<char>>,
    saved_main_col: usize,
    esc_state: EscState,
    csi_buf: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EscState {
    Normal,
    Esc,
    Csi,
    Osc,
    OscEsc,
    Charset,
}

impl Default for TerminalScreen {
    fn default() -> Self {
        Self {
            lines: vec![Vec::new()],
            col: 0,
            alt_screen: false,
            alt_row: 0,
            viewport_rows: 28,
            saved_main_lines: Vec::new(),
            saved_main_col: 0,
            esc_state: EscState::Normal,
            csi_buf: String::new(),
        }
    }
}

impl TerminalScreen {
    pub fn push_text(&mut self, text: &str) {
        for ch in text.chars() {
            match self.esc_state {
                EscState::Normal => match ch {
                    '\x1b' => self.esc_state = EscState::Esc,
                    '\r' => {
                        self.col = 0;
                    }
                    '\n' => {
                        if self.alt_screen {
                            if self.alt_row + 1 < self.viewport_rows {
                                self.alt_row += 1;
                            } else {
                                if !self.lines.is_empty() {
                                    self.lines.remove(0);
                                }
                                self.lines.push(Vec::new());
                            }
                            while self.lines.len() <= self.alt_row {
                                self.lines.push(Vec::new());
                            }
                            self.col = 0;
                        } else {
                            self.lines.push(Vec::new());
                            self.col = 0;
                            if self.lines.len() > 600 {
                                let excess = self.lines.len() - 600;
                                self.lines.drain(0..excess);
                            }
                        }
                    }
                    '\x08' | '\x7f' => {
                        if self.col > 0 {
                            self.col -= 1;
                            if !self.alt_screen {
                                if let Some(last) = self.lines.last_mut() {
                                    if self.col < last.len() {
                                        last.remove(self.col);
                                    }
                                }
                            }
                        }
                    }
                    '\t' => {
                        let spaces = 4 - (self.col % 4);
                        for _ in 0..spaces {
                            self.put_char(' ');
                        }
                    }
                    c if c.is_control() => {}
                    c => self.put_char(c),
                },
                EscState::Esc => match ch {
                    '[' => {
                        self.csi_buf.clear();
                        self.esc_state = EscState::Csi;
                    }
                    ']' => self.esc_state = EscState::Osc,
                    '(' | ')' | '*' | '+' => self.esc_state = EscState::Charset,
                    'M' => {
                        if self.alt_screen {
                            if self.alt_row > 0 {
                                self.alt_row -= 1;
                            } else {
                                self.lines.insert(0, Vec::new());
                                if self.lines.len() > self.viewport_rows {
                                    self.lines.pop();
                                }
                            }
                        }
                        self.esc_state = EscState::Normal;
                    }
                    _ => self.esc_state = EscState::Normal,
                },
                EscState::Charset => {
                    self.esc_state = EscState::Normal;
                }
                EscState::Csi => {
                    if ('@'..='~').contains(&ch) {
                        self.handle_csi(ch);
                        self.esc_state = EscState::Normal;
                    } else if self.csi_buf.len() < 32 {
                        self.csi_buf.push(ch);
                    }
                }
                EscState::Osc => match ch {
                    '\x07' => self.esc_state = EscState::Normal,
                    '\x1b' => self.esc_state = EscState::OscEsc,
                    _ => {}
                },
                EscState::OscEsc => {
                    self.esc_state = EscState::Normal;
                }
            }
        }
    }

    fn active_row_idx(&mut self) -> usize {
        if self.alt_screen {
            while self.lines.len() <= self.alt_row {
                self.lines.push(Vec::new());
            }
            self.alt_row
        } else {
            if self.lines.is_empty() {
                self.lines.push(Vec::new());
            }
            self.lines.len() - 1
        }
    }

    fn put_char(&mut self, c: char) {
        let r = self.active_row_idx();
        let row = &mut self.lines[r];
        if self.col < row.len() {
            row[self.col] = c;
        } else {
            while row.len() < self.col {
                row.push(' ');
            }
            row.push(c);
        }
        self.col += 1;
    }

    fn handle_csi(&mut self, final_ch: char) {
        let raw = self.csi_buf.trim().to_string();
        match final_ch {
            'h' if raw == "?1049" || raw == "?47" || raw == "?1047" => {
                if !self.alt_screen {
                    self.saved_main_lines = std::mem::take(&mut self.lines);
                    self.saved_main_col = self.col;
                    self.alt_screen = true;
                    self.lines = vec![Vec::new(); self.viewport_rows];
                    self.alt_row = 0;
                    self.col = 0;
                }
            }
            'l' if raw == "?1049" || raw == "?47" || raw == "?1047" => {
                if self.alt_screen {
                    self.lines = std::mem::take(&mut self.saved_main_lines);
                    if self.lines.is_empty() {
                        self.lines.push(Vec::new());
                    }
                    self.col = self.saved_main_col;
                    self.alt_screen = false;
                    self.alt_row = 0;
                }
            }
            'K' => {
                let r = self.active_row_idx();
                let row = &mut self.lines[r];
                if raw == "2" {
                    row.clear();
                    self.col = 0;
                } else if raw == "1" {
                    let end = self.col.min(row.len());
                    for ch in &mut row[..end] {
                        *ch = ' ';
                    }
                } else {
                    row.truncate(self.col.min(row.len()));
                }
            }
            'J' => {
                if raw == "2" || raw == "3" {
                    if self.alt_screen {
                        self.lines = vec![Vec::new(); self.viewport_rows];
                        self.alt_row = 0;
                    } else {
                        self.lines.clear();
                        self.lines.push(Vec::new());
                    }
                    self.col = 0;
                } else if raw.is_empty() || raw == "0" {
                    let r = self.active_row_idx();
                    let keep = self.col.min(self.lines[r].len());
                    self.lines[r].truncate(keep);
                    for line in self.lines.iter_mut().skip(r + 1) {
                        line.clear();
                    }
                }
            }
            'H' | 'f' => {
                if self.alt_screen {
                    let mut parts = raw.split(';');
                    let r = parts
                        .next()
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(1)
                        .max(1);
                    let c = parts
                        .next()
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(1)
                        .max(1);
                    self.alt_row = (r - 1).min(self.viewport_rows.saturating_sub(1));
                    self.col = c - 1;
                }
            }
            'A' => {
                let n = raw.parse::<usize>().unwrap_or(1).max(1);
                if self.alt_screen {
                    self.alt_row = self.alt_row.saturating_sub(n);
                }
            }
            'B' => {
                let n = raw.parse::<usize>().unwrap_or(1).max(1);
                if self.alt_screen {
                    self.alt_row = (self.alt_row + n).min(self.viewport_rows.saturating_sub(1));
                }
            }
            'G' => {
                let n = raw.parse::<usize>().unwrap_or(1).max(1);
                self.col = n - 1;
            }
            'C' => {
                let n = raw.parse::<usize>().unwrap_or(1).max(1);
                self.col += n;
            }
            'D' => {
                let n = raw.parse::<usize>().unwrap_or(1).max(1);
                self.col = self.col.saturating_sub(n);
            }
            _ => {}
        }
    }

    pub fn visible_lines(&self, max_lines: usize) -> &[Vec<char>] {
        let start = self.lines.len().saturating_sub(max_lines);
        &self.lines[start..]
    }

    pub fn extract_selection(
        &self,
        max_lines: usize,
        a: (usize, usize),
        b: (usize, usize),
    ) -> String {
        let vis = self.visible_lines(max_lines);
        if vis.is_empty() {
            return String::new();
        }
        let ((r0, c0), (r1, c1)) = if a <= b { (a, b) } else { (b, a) };
        let mut out = Vec::new();
        for r in r0..=r1.min(vis.len() - 1) {
            let line = &vis[r];
            let start_c = if r == r0 { c0 } else { 0 };
            let end_c = if r == r1 { c1 } else { line.len() };
            let s = start_c.min(line.len());
            let e = end_c.min(line.len());
            if s < e {
                out.push(line[s..e].iter().collect::<String>());
            } else {
                out.push(String::new());
            }
        }
        out.join("\n")
    }
}

pub struct TerminalTabInfo {
    pub term_id: u32,
    pub title: String,
    pub exited: Option<i32>,
    pub screen: TerminalScreen,
}

pub struct ToolsWindowModel<'a> {
    pub theme: ThemeMode,
    pub is_maximized: bool,
    pub drawer_mode: bool,
    pub target_label: &'a str,
    pub connected: bool,
    pub can_reconnect: bool,
    pub status_text: &'a str,
    pub active_tab: ToolTab,
    pub hovered: Option<ToolsHitRegion>,
    pub pressed: Option<ToolsHitRegion>,
    // Files
    pub local_dir: &'a str,
    pub local_entries: &'a [FileEntry],
    pub local_selected: Option<usize>,
    pub local_scroll: usize,
    pub local_dropdown_open: bool,
    pub remote_dir: &'a str,
    pub remote_entries: &'a [FileEntry],
    pub remote_selected: Option<usize>,
    pub remote_scroll: usize,
    pub remote_dropdown_open: bool,
    pub transfers: &'a [TransferItem],
    // Terminal
    pub terminals: &'a [TerminalTabInfo],
    pub active_term_idx: usize,
    pub terminal_font_size: f32,
    pub terminal_locked: bool,
    pub terminal_lock_user: &'a str,
    pub terminal_lock_error: &'a str,
    pub term_sel: Option<((usize, usize), (usize, usize))>,
    // PortForward
    pub port_rules: &'a [PortMapRuleSnapshot],
}

impl FluentD2DRenderer {
    pub fn render_tools_window(
        &mut self,
        hwnd: HWND,
        rect_px: RECT,
        model: &ToolsWindowModel<'_>,
    ) -> windows::core::Result<(Vec<ToolsHitZone>, ToolsEditSlots)> {
        let w_px = (rect_px.right - rect_px.left).max(1) as u32;
        let h_px = (rect_px.bottom - rect_px.top).max(1) as u32;
        self.ensure_target(hwnd, w_px, h_px)?;
        let Some(rt) = self.target.clone() else {
            return Ok((Vec::new(), ToolsEditSlots::default()));
        };

        let mut zones = Vec::new();
        let mut slots = ToolsEditSlots::default();
        let scale = self.last_dpi / 96.0;
        let fw = (w_px as f32) / scale;
        let fh = (h_px as f32) / scale;
        let p = Palette::for_theme(model.theme);

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&p.canvas));

            // Header bar (54dp)
            let header_h = 54.0_f32;
            fill_rect(&rt, d2d_rect(0.0, 0.0, fw, header_h), p.card)?;
            fill_rect(&rt, d2d_rect(0.0, header_h - 1.0, fw, header_h), p.divider)?;

            let right_end = if model.drawer_mode {
                let close_r = d2d_rect(fw - 42.0, 11.0, fw - 10.0, 43.0);
                zones.push(ToolsHitZone { id: ToolsHitRegion::BtnWinClose, rect: close_r });
                let hov = model.hovered == Some(ToolsHitRegion::BtnWinClose);
                let pre = model.pressed == Some(ToolsHitRegion::BtnWinClose) && hov;
                if pre {
                    fill_rounded(&rt, close_r, 6.0, p.panel)?;
                } else if hov {
                    fill_rounded(&rt, close_r, 6.0, p.hover)?;
                }
                let cx = (close_r.left + close_r.right) * 0.5;
                let cy = (close_r.top + close_r.bottom) * 0.5;
                let brush = make_brush(&rt, if hov { p.text_primary } else { p.text_secondary })?;
                let stroke = self.round_stroke();
                let ss = stroke.as_ref();
                rt.DrawLine(D2D_POINT_2F { x: cx - 4.5, y: cy - 4.5 }, D2D_POINT_2F { x: cx + 4.5, y: cy + 4.5 }, &brush, 1.35, ss);
                rt.DrawLine(D2D_POINT_2F { x: cx + 4.5, y: cy - 4.5 }, D2D_POINT_2F { x: cx - 4.5, y: cy + 4.5 }, &brush, 1.35, ss);
                fw - 48.0
            } else {
                // Reuse caption button geometry (42dp * 3 on top right)
                let mapped_hover = map_caption_hit(model.hovered);
                let mapped_press = map_caption_hit(model.pressed);
                self.zones.clear();
                let r_end = self.draw_caption_btns(
                    &rt,
                    fw,
                    10.0,
                    34.0,
                    model.is_maximized,
                    mapped_hover,
                    mapped_press,
                    false,
                    &p,
                )? - 10.0;
                for z in self.zones.drain(..) {
                    let mapped = match z.id {
                        HitRegion::BtnWinMin => ToolsHitRegion::BtnWinMin,
                        HitRegion::BtnWinMax => ToolsHitRegion::BtnWinMax,
                        HitRegion::BtnWinClose => ToolsHitRegion::BtnWinClose,
                        _ => continue,
                    };
                    zones.push(ToolsHitZone { id: mapped, rect: z.rect });
                }
                r_end
            };

            // Center/Left: 3-tab segmented switcher
            let seg_w = if model.drawer_mode { 252.0_f32 } else { 276.0_f32 };
            let seg_x = if model.drawer_mode {
                14.0_f32
            } else {
                ((fw - seg_w) * 0.5).max(230.0).min(right_end - seg_w - 14.0)
            };
            let left_max_x = (seg_x - 14.0).max(160.0);

            if !model.drawer_mode {
                // Left: App icon + Device name + concise status
                self.draw_app_icon(&rt, 16.0, 14.0, 26.0, &p)?;
                draw_text(
                    &rt,
                    model.target_label,
                    &self.fmt_h2,
                    d2d_rect(50.0, 8.0, left_max_x, 30.0),
                    p.text_primary,
                )?;
                let dot_color = if model.connected {
                    p.online
                } else if model.can_reconnect {
                    p.danger
                } else {
                    p.brand
                };
                fill_rounded(&rt, d2d_rect(50.0, 35.0, 57.0, 42.0), 3.5, dot_color)?;
                let status_right = if model.can_reconnect {
                    (left_max_x - 62.0).max(120.0)
                } else {
                    left_max_x
                };
                draw_text(
                    &rt,
                    model.status_text,
                    &self.fmt_small_ellipsis,
                    d2d_rect(63.0, 30.0, status_right, 47.0),
                    p.text_secondary,
                )?;
                if model.can_reconnect {
                    self.draw_tool_btn(
                        &rt,
                        ToolsHitRegion::Reconnect,
                        "重连",
                        d2d_rect(status_right + 6.0, 27.0, status_right + 56.0, 48.0),
                        true,
                        false,
                        model.hovered,
                        model.pressed,
                        &p,
                        &mut zones,
                    )?;
                }
            } else {
                let status_x = seg_x + seg_w + 12.0;
                if status_x + 40.0 < right_end {
                    let dot_color = if model.connected {
                        p.online
                    } else if model.can_reconnect {
                        p.danger
                    } else {
                        p.brand
                    };
                    fill_rounded(&rt, d2d_rect(status_x, 23.5, status_x + 7.0, 30.5), 3.5, dot_color)?;
                    draw_text(
                        &rt,
                        model.status_text,
                        &self.fmt_small_ellipsis,
                        d2d_rect(status_x + 12.0, 16.0, right_end - 6.0, 38.0),
                        p.text_secondary,
                    )?;
                }
            }

            let seg_rect = d2d_rect(seg_x, 9.0, seg_x + seg_w, 45.0);
            fill_rounded(&rt, seg_rect, 9.0, p.panel)?;
            stroke_rounded(&rt, seg_rect, 9.0, 1.0, p.stroke)?;
            let tabs = [
                (ToolsHitRegion::TabFiles, ToolTab::Files, "文件传输"),
                (ToolsHitRegion::TabTerminal, ToolTab::Terminal, "远程终端"),
                (ToolsHitRegion::TabPortForward, ToolTab::PortForward, "端口映射"),
            ];
            let tab_w = (seg_w - 8.0) / 3.0;
            for (i, (reg, tab, label)) in tabs.iter().enumerate() {
                let tx = seg_x + 4.0 + (i as f32) * tab_w;
                let tr = d2d_rect(tx, 12.0, tx + tab_w, 42.0);
                let active = model.active_tab == *tab;
                let hovered = model.hovered == Some(*reg);
                if active {
                    fill_rounded(&rt, tr, 7.0, p.brand)?;
                } else if hovered {
                    fill_rounded(&rt, tr, 7.0, p.hover)?;
                }
                let fg = if active { rgb(255, 255, 255) } else { p.text_secondary };
                draw_text(&rt, label, &self.fmt_btn, tr, fg)?;
                zones.push(ToolsHitZone { id: *reg, rect: tr });
            }

            let content_top = header_h + 14.0;
            let content_rect = d2d_rect(16.0, content_top, fw - 16.0, fh - 16.0);
            match model.active_tab {
                ToolTab::Files => {
                    slots = self.render_files_tab(&rt, content_rect, model, &p, &mut zones)?;
                }
                ToolTab::Terminal => {
                    let (mut tz, ts) = self.render_terminal_tab(&rt, content_rect, model, &p)?;
                    zones.append(&mut tz);
                    slots = ts;
                }
                ToolTab::PortForward => {
                    slots = self.render_portmap_tab(&rt, content_rect, model, &p, &mut zones)?;
                }
            }

            if model.drawer_mode {
                stroke_rounded(&rt, d2d_rect(0.5, 0.5, fw - 0.5, fh - 0.5), 10.0, 1.0, p.stroke)?;
                let grip_y = (fh - 28.0) * 0.5;
                fill_rounded(&rt, d2d_rect(3.0, grip_y, 6.0, grip_y + 28.0), 1.5, p.stroke_hi)?;
            }

            let hr = rt.EndDraw(None, None);
            if hr.is_err() {
                self.target = None;
                self.icon_bmp = None;
            }
        }
        Ok((zones, slots))
    }

    fn render_files_tab(
        &self,
        rt: &ID2D1HwndRenderTarget,
        area: D2D_RECT_F,
        model: &ToolsWindowModel<'_>,
        p: &Palette,
        zones: &mut Vec<ToolsHitZone>,
    ) -> windows::core::Result<ToolsEditSlots> {
        let queue_h = 98.0_f32;
        let panes_bottom = (area.bottom - queue_h - 12.0).max(area.top + 180.0);
        let mid_gap = 12.0_f32;
        let pane_w = ((area.right - area.left - mid_gap) * 0.5).max(220.0);

        let left_rect = d2d_rect(area.left, area.top, area.left + pane_w, panes_bottom);
        let right_rect = d2d_rect(area.left + pane_w + mid_gap, area.top, area.right, panes_bottom);

        let mut slots = ToolsEditSlots::default();
        slots.local_path = Some(self.render_file_pane(
            rt,
            left_rect,
            "本机文件",
            model.local_dir,
            model.local_entries,
            model.local_selected,
            model.local_scroll,
            true,
            model,
            p,
            zones,
        )?);
        slots.remote_path = Some(self.render_file_pane(
            rt,
            right_rect,
            "远端文件",
            model.remote_dir,
            model.remote_entries,
            model.remote_selected,
            model.remote_scroll,
            false,
            model,
            p,
            zones,
        )?);

        // Draw floating quick-directory dropdown on top of panes when open
        if model.local_dropdown_open {
            self.render_quick_dir_dropdown(rt, left_rect, true, model, p, zones)?;
        }
        if model.remote_dropdown_open {
            self.render_quick_dir_dropdown(rt, right_rect, false, model, p, zones)?;
        }

        // Bottom transfer queue
        let q_rect = d2d_rect(area.left, panes_bottom + 12.0, area.right, area.bottom);
        draw_card_surface(rt, q_rect, 10.0, p)?;
        draw_text(
            rt,
            &format!("传输队列 ({})", model.transfers.len()),
            &self.fmt_h2,
            d2d_rect(q_rect.left + 14.0, q_rect.top + 8.0, q_rect.left + 200.0, q_rect.top + 32.0),
            p.text_primary,
        )?;
        self.draw_tool_btn(
            rt,
            ToolsHitRegion::FilesClearFinished,
            "清除已完成",
            d2d_rect(q_rect.right - 104.0, q_rect.top + 7.0, q_rect.right - 12.0, q_rect.top + 33.0),
            false,
            false,
            model.hovered,
            model.pressed,
            p,
            zones,
        )?;

        if model.transfers.is_empty() {
            draw_text(
                rt,
                "暂无传输任务 — 在左侧选择文件点击「上传」，或在右侧选择文件点击「下载」",
                &self.fmt_small,
                d2d_rect(q_rect.left + 14.0, q_rect.top + 44.0, q_rect.right - 14.0, q_rect.bottom - 10.0),
                p.text_secondary,
            )?;
        } else {
            let mut y = q_rect.top + 38.0;
            for item in model.transfers.iter().rev().take(2) {
                let dir_icon = match item.direction {
                    TransferDirection::Upload => "↑ 上传",
                    TransferDirection::Download => "↓ 下载",
                };
                let pct = if item.total_bytes > 0 {
                    ((item.done_bytes as f64 / item.total_bytes as f64) * 100.0).min(100.0)
                } else {
                    0.0
                };
                let status_str = match item.status {
                    TransferStatus::Active => format!("{pct:.0}%"),
                    TransferStatus::Done => "已完成".to_string(),
                    TransferStatus::Failed => item
                        .error
                        .clone()
                        .unwrap_or_else(|| "失败".to_string()),
                    TransferStatus::Cancelled => "已取消".to_string(),
                };
                let line = format!(
                    "{dir_icon}  {}   ·   {}/{}   ·   {status_str}",
                    item.name,
                    format_bytes(item.done_bytes),
                    format_bytes(item.total_bytes)
                );
                draw_text(
                    rt,
                    &line,
                    &self.fmt_small_ellipsis,
                    d2d_rect(q_rect.left + 14.0, y, q_rect.right - 88.0, y + 26.0),
                    p.text_primary,
                )?;
                if matches!(item.status, TransferStatus::Active) {
                    self.draw_tool_btn(
                        rt,
                        ToolsHitRegion::FilesCancelTransfer(item.id),
                        "取消",
                        d2d_rect(q_rect.right - 74.0, y + 1.0, q_rect.right - 12.0, y + 25.0),
                        false,
                        true,
                        model.hovered,
                        model.pressed,
                        p,
                        zones,
                    )?;
                }
                y += 30.0;
            }
        }
        Ok(slots)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_file_pane(
        &self,
        rt: &ID2D1HwndRenderTarget,
        rect: D2D_RECT_F,
        title: &str,
        dir_path: &str,
        entries: &[FileEntry],
        selected: Option<usize>,
        scroll: usize,
        is_local: bool,
        model: &ToolsWindowModel<'_>,
        p: &Palette,
        zones: &mut Vec<ToolsHitZone>,
    ) -> windows::core::Result<EditSlot> {
        draw_card_surface(rt, rect, 10.0, p)?;
        let header_y = rect.top + 10.0;
        let pane_title = format!("{title} ({})", entries.len());
        draw_text(
            rt,
            &pane_title,
            &self.fmt_h2,
            d2d_rect(rect.left + 14.0, header_y, rect.right - 144.0, header_y + 24.0),
            p.text_primary,
        )?;

        let (up_reg, ref_reg) = if is_local {
            (ToolsHitRegion::FilesLocalUp, ToolsHitRegion::FilesLocalRefresh)
        } else {
            (ToolsHitRegion::FilesRemoteUp, ToolsHitRegion::FilesRemoteRefresh)
        };
        self.draw_tool_btn(
            rt,
            up_reg,
            "上级",
            d2d_rect(rect.right - 134.0, header_y, rect.right - 76.0, header_y + 26.0),
            false,
            false,
            model.hovered,
            model.pressed,
            p,
            zones,
        )?;
        self.draw_tool_btn(
            rt,
            ref_reg,
            "刷新",
            d2d_rect(rect.right - 70.0, header_y, rect.right - 12.0, header_y + 26.0),
            false,
            false,
            model.hovered,
            model.pressed,
            p,
            zones,
        )?;

        // Editable path bar + Dropdown (▾) + Go button
        let path_y = header_y + 32.0;
        let dd_w = 32.0_f32;
        let go_w = 50.0_f32;
        let path_w = (rect.right - rect.left - 24.0 - dd_w - go_w - 10.0).max(110.0);
        let path_slot = self.draw_inline_edit_box(rt, rect.left + 12.0, path_y, path_w, p)?;
        let dd_x = rect.left + 12.0 + path_w + 5.0;
        let dd_reg = if is_local {
            ToolsHitRegion::FilesLocalDropdown
        } else {
            ToolsHitRegion::FilesRemoteDropdown
        };
        let dd_rect = d2d_rect(dd_x, path_y, dd_x + dd_w, path_y + 34.0);
        let dd_open = if is_local { model.local_dropdown_open } else { model.remote_dropdown_open };
        self.draw_tool_btn(
            rt,
            dd_reg,
            "",
            dd_rect,
            dd_open,
            false,
            model.hovered,
            model.pressed,
            p,
            zones,
        )?;
        let chev_color = if dd_open { rgb(255, 255, 255) } else { p.text_primary };
        if let Ok(chev_brush) = make_brush(rt, chev_color) {
            let cx = (dd_rect.left + dd_rect.right) * 0.5;
            let cy = (dd_rect.top + dd_rect.bottom) * 0.5;
            unsafe {
                rt.DrawLine(
                    D2D_POINT_2F { x: cx - 4.5, y: cy - 2.0 },
                    D2D_POINT_2F { x: cx, y: cy + 2.5 },
                    &chev_brush,
                    1.6,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F { x: cx, y: cy + 2.5 },
                    D2D_POINT_2F { x: cx + 4.5, y: cy - 2.0 },
                    &chev_brush,
                    1.6,
                    None,
                );
            }
        }
        let go_reg = if is_local {
            ToolsHitRegion::FilesLocalGo
        } else {
            ToolsHitRegion::FilesRemoteGo
        };
        self.draw_tool_btn(
            rt,
            go_reg,
            "前往",
            d2d_rect(dd_x + dd_w + 5.0, path_y, rect.right - 12.0, path_y + 34.0),
            false,
            false,
            model.hovered,
            model.pressed,
            p,
            zones,
        )?;

        // File list rows
        let list_top = path_y + 42.0;
        let footer_h = 44.0_f32;
        let list_bottom = rect.bottom - footer_h;
        let row_h = 28.0_f32;
        let max_rows = ((list_bottom - list_top) / row_h).floor().max(1.0) as usize;

        if entries.is_empty() {
            let empty_msg = if !is_local && model.can_reconnect {
                "连接已断开，请点击左上角「重连」恢复工具通道"
            } else if dir_path.is_empty() {
                "正在读取远端目录..."
            } else {
                "当前目录为空"
            };
            draw_text(
                rt,
                empty_msg,
                &self.fmt_small,
                d2d_rect(rect.left + 18.0, list_top + 12.0, rect.right - 18.0, list_top + 38.0),
                p.text_secondary,
            )?;
        }

        for (vis_idx, entry_idx) in (scroll..entries.len()).take(max_rows).enumerate() {
            let entry = &entries[entry_idx];
            let ry = list_top + (vis_idx as f32) * row_h;
            let row_rect = d2d_rect(rect.left + 10.0, ry, rect.right - 10.0, ry + row_h - 2.0);
            let reg = if is_local {
                ToolsHitRegion::FilesLocalRow(entry_idx)
            } else {
                ToolsHitRegion::FilesRemoteRow(entry_idx)
            };
            let is_sel = selected == Some(entry_idx);
            let is_hov = model.hovered == Some(reg);
            if is_sel {
                fill_rounded(rt, row_rect, 6.0, p.brand_soft)?;
            } else if is_hov {
                fill_rounded(rt, row_rect, 6.0, p.hover)?;
            }
            // Crisp vector folder/file icon
            let ix = row_rect.left + 8.0;
            let iy = row_rect.top + 7.0;
            if entry.is_dir {
                fill_rounded(rt, d2d_rect(ix, iy - 1.5, ix + 6.0, iy + 3.0), 1.5, p.brand)?;
                fill_rounded(rt, d2d_rect(ix, iy + 1.0, ix + 13.0, iy + 11.5), 2.0, p.brand)?;
            } else {
                fill_rounded(rt, d2d_rect(ix + 1.5, iy, ix + 11.5, iy + 12.0), 2.0, p.text_secondary)?;
                fill_rounded(rt, d2d_rect(ix + 3.5, iy + 3.5, ix + 9.5, iy + 5.0), 0.8, p.card)?;
                fill_rounded(rt, d2d_rect(ix + 3.5, iy + 6.5, ix + 9.5, iy + 8.0), 0.8, p.card)?;
            }
            draw_text(
                rt,
                &entry.name,
                &self.fmt_small_ellipsis,
                d2d_rect(row_rect.left + 28.0, row_rect.top + 4.0, row_rect.right - 82.0, row_rect.bottom - 2.0),
                if is_sel { p.brand_soft_fg } else { p.text_primary },
            )?;
            let size_label = if entry.is_dir {
                "文件夹".to_string()
            } else {
                format_bytes(entry.size)
            };
            draw_text(
                rt,
                &size_label,
                &self.fmt_small_ellipsis,
                d2d_rect(row_rect.right - 82.0, row_rect.top + 4.0, row_rect.right - 10.0, row_rect.bottom - 2.0),
                p.text_secondary,
            )?;
            zones.push(ToolsHitZone { id: reg, rect: row_rect });
        }

        if entries.len() > max_rows {
            let total_h = (entries.len() as f32) * row_h;
            let view_h = (max_rows as f32) * row_h;
            let max_scroll = (total_h - view_h).max(0.0);
            let cur_scroll = ((scroll as f32) * row_h).min(max_scroll);
            draw_subtle_scrollbar(
                rt,
                rect.right - 4.0,
                list_top + 2.0,
                list_bottom - 4.0,
                cur_scroll,
                max_scroll,
                view_h,
                total_h,
                model.theme,
            )?;
        }

        // Footer action buttons
        let btn_y = rect.bottom - 36.0;
        if is_local {
            let can_upload = selected
                .and_then(|i| entries.get(i))
                .map(|e| !e.is_dir)
                .unwrap_or(false);
            self.draw_tool_btn(
                rt,
                ToolsHitRegion::FilesUploadSelected,
                "上传选中文件 →",
                d2d_rect(rect.right - 156.0, btn_y, rect.right - 12.0, btn_y + 28.0),
                can_upload,
                false,
                model.hovered,
                model.pressed,
                p,
                zones,
            )?;
        } else {
            let can_download = selected
                .and_then(|i| entries.get(i))
                .map(|e| !e.is_dir)
                .unwrap_or(false);
            self.draw_tool_btn(
                rt,
                ToolsHitRegion::FilesDownloadSelected,
                "← 下载选中文件",
                d2d_rect(rect.left + 12.0, btn_y, rect.left + 156.0, btn_y + 28.0),
                can_download,
                false,
                model.hovered,
                model.pressed,
                p,
                zones,
            )?;
            if selected.is_some() {
                self.draw_tool_btn(
                    rt,
                    ToolsHitRegion::FilesRemoteDelete,
                    "删除远端",
                    d2d_rect(rect.right - 92.0, btn_y, rect.right - 12.0, btn_y + 28.0),
                    false,
                    true,
                    model.hovered,
                    model.pressed,
                    p,
                    zones,
                )?;
            }
        }
        Ok(path_slot)
    }

    fn render_quick_dir_dropdown(
        &self,
        rt: &ID2D1HwndRenderTarget,
        pane_rect: D2D_RECT_F,
        is_local: bool,
        model: &ToolsWindowModel<'_>,
        p: &Palette,
        zones: &mut Vec<ToolsHitZone>,
    ) -> windows::core::Result<()> {
        let items: &[(&str, &str)] = if is_local {
            &[
                ("主目录", "用户目录"),
                ("桌面", "Desktop"),
                ("下载", "Downloads"),
                ("文档", "Documents"),
            ]
        } else {
            &[
                ("主目录", "远端用户目录"),
                ("桌面", "Desktop"),
                ("下载", "Downloads"),
                ("文档", "Documents"),
                ("根目录", "/"),
            ]
        };
        let menu_w = 192.0_f32;
        let row_h = 30.0_f32;
        let menu_h = (items.len() as f32) * row_h + 12.0;
        let menu_right = pane_rect.right - 12.0;
        let menu_left = (menu_right - menu_w).max(pane_rect.left + 12.0);
        let menu_top = pane_rect.top + 80.0;
        let menu_rect = d2d_rect(menu_left, menu_top, menu_right, menu_top + menu_h);

        fill_rounded(rt, menu_rect, 8.0, p.card)?;
        stroke_rounded(rt, menu_rect, 8.0, 1.0, p.stroke_hi)?;

        for (idx, (label, sub)) in items.iter().enumerate() {
            let iy = menu_top + 6.0 + (idx as f32) * row_h;
            let item_r = d2d_rect(menu_left + 6.0, iy, menu_right - 6.0, iy + row_h - 2.0);
            let reg = if is_local {
                ToolsHitRegion::FilesLocalQuick(idx)
            } else {
                ToolsHitRegion::FilesRemoteQuick(idx)
            };
            if model.hovered == Some(reg) {
                fill_rounded(rt, item_r, 6.0, p.brand_soft)?;
            }
            draw_text(
                rt,
                label,
                &self.fmt_small,
                d2d_rect(item_r.left + 10.0, item_r.top + 5.0, item_r.left + 80.0, item_r.bottom - 3.0),
                if model.hovered == Some(reg) { p.brand_soft_fg } else { p.text_primary },
            )?;
            draw_text(
                rt,
                sub,
                &self.fmt_small,
                d2d_rect(item_r.left + 82.0, item_r.top + 5.0, item_r.right - 8.0, item_r.bottom - 3.0),
                p.text_secondary,
            )?;
            zones.push(ToolsHitZone { id: reg, rect: item_r });
        }
        Ok(())
    }

    fn render_terminal_tab(
        &self,
        rt: &ID2D1HwndRenderTarget,
        area: D2D_RECT_F,
        model: &ToolsWindowModel<'_>,
        p: &Palette,
    ) -> windows::core::Result<(Vec<ToolsHitZone>, ToolsEditSlots)> {
        let mut zones = Vec::new();
        let mut slots = ToolsEditSlots::default();
        let bar_h = 38.0_f32;
        let mut x = area.left;
        for (idx, term) in model.terminals.iter().enumerate() {
            let tw = 128.0_f32;
            let tr = d2d_rect(x, area.top, x + tw, area.top + 30.0);
            let active = idx == model.active_term_idx;
            fill_rounded(rt, tr, 7.0, if active { p.brand } else { p.card })?;
            if !active {
                stroke_rounded(rt, tr, 7.0, 1.0, p.stroke)?;
            }
            let title = if term.exited.is_some() {
                format!("{} (已退出)", term.title)
            } else {
                term.title.clone()
            };
            draw_text(
                rt,
                &title,
                &self.fmt_small,
                d2d_rect(tr.left + 10.0, tr.top + 6.0, tr.right - 26.0, tr.bottom - 4.0),
                if active { rgb(255, 255, 255) } else { p.text_primary },
            )?;
            zones.push(ToolsHitZone {
                id: ToolsHitRegion::TermSelectSession(idx),
                rect: d2d_rect(tr.left, tr.top, tr.right - 24.0, tr.bottom),
            });
            let close_r = d2d_rect(tr.right - 22.0, tr.top + 4.0, tr.right - 4.0, tr.bottom - 4.0);
            draw_text(
                rt,
                "×",
                &self.fmt_small_center,
                close_r,
                if active { rgb(255, 255, 255) } else { p.text_secondary },
            )?;
            zones.push(ToolsHitZone {
                id: ToolsHitRegion::TermCloseSession(idx),
                rect: close_r,
            });
            x += tw + 8.0;
        }
        self.draw_tool_btn(
            rt,
            ToolsHitRegion::TermNewSession,
            "+ 新建终端",
            d2d_rect(x, area.top, x + 104.0, area.top + 30.0),
            true,
            false,
            model.hovered,
            model.pressed,
            p,
            &mut zones,
        )?;
        self.draw_tool_btn(
            rt,
            ToolsHitRegion::TermFontSmaller,
            "A-",
            d2d_rect(area.right - 76.0, area.top, area.right - 42.0, area.top + 30.0),
            false,
            false,
            model.hovered,
            model.pressed,
            p,
            &mut zones,
        )?;
        self.draw_tool_btn(
            rt,
            ToolsHitRegion::TermFontLarger,
            "A+",
            d2d_rect(area.right - 38.0, area.top, area.right - 4.0, area.top + 30.0),
            false,
            false,
            model.hovered,
            model.pressed,
            p,
            &mut zones,
        )?;
        if area.right - (x + 116.0) > 250.0 {
            draw_text(
                rt,
                &format!("字号 {:.0} · 拖拽选区 · Ctrl+C 复制/中断", model.terminal_font_size),
                &self.fmt_small,
                d2d_rect(area.right - 290.0, area.top + 6.0, area.right - 86.0, area.top + 28.0),
                p.text_secondary,
            )?;
        }

        let term_rect = d2d_rect(area.left, area.top + bar_h, area.right, area.bottom);
        fill_rounded(rt, term_rect, 10.0, rgb(0x0D, 0x11, 0x17))?;
        stroke_rounded(rt, term_rect, 10.0, 1.0, rgba(255, 255, 255, 0.10))?;

        if model.terminal_locked {
            let mw = 360.0_f32;
            let mh = 186.0_f32;
            let mx = (term_rect.left + term_rect.right - mw) * 0.5;
            let my = (term_rect.top + term_rect.bottom - mh) * 0.5;
            let card = d2d_rect(mx, my, mx + mw, my + mh);
            draw_card_surface(rt, card, 12.0, p)?;
            let user_hint = if model.terminal_lock_user.is_empty() {
                "远端终端已锁定，请输入被控端系统密码解锁".to_string()
            } else {
                format!("请输入 {} 的系统登录密码以解锁终端", model.terminal_lock_user)
            };
            draw_text(rt, &user_hint, &self.fmt_small, d2d_rect(mx + 20.0, my + 20.0, mx + mw - 20.0, my + 48.0), p.text_primary)?;
            let pass_r = d2d_rect(mx + 20.0, my + 56.0, mx + mw - 20.0, my + 92.0);
            fill_rounded(rt, pass_r, 8.0, p.input_bg)?;
            stroke_rounded(rt, pass_r, 8.0, 1.2, p.brand)?;
            slots.term_unlock_pass = Some(EditSlot {
                x: (pass_r.left + 8.0).round() as i32,
                y: (pass_r.top + 6.0).round() as i32,
                w: (mw - 56.0).max(60.0).round() as i32,
                h: 24,
            });
            if !model.terminal_lock_error.is_empty() {
                draw_text(rt, model.terminal_lock_error, &self.fmt_small, d2d_rect(mx + 20.0, my + 98.0, mx + mw - 20.0, my + 122.0), p.danger)?;
            }
            self.draw_tool_btn(
                rt,
                ToolsHitRegion::TermUnlockSubmit,
                "解锁终端",
                d2d_rect(mx + 20.0, my + mh - 54.0, mx + mw - 20.0, my + mh - 18.0),
                true,
                false,
                model.hovered,
                model.pressed,
                p,
                &mut zones,
            )?;
            return Ok((zones, slots));
        }

        let line_h = (model.terminal_font_size * 1.32).max(14.0);
        let text_area = d2d_rect(
            term_rect.left + 14.0,
            term_rect.top + 12.0,
            term_rect.right - 14.0,
            term_rect.bottom - 12.0,
        );
        let max_lines = (((text_area.bottom - text_area.top) / line_h).floor().max(5.0)) as usize;
        let sample: Vec<u16> = "MMMMMMMMMM".encode_utf16().collect();
        let char_w = unsafe {
            self.dwrite
                .CreateTextLayout(&sample, &self.fmt_term, 400.0, line_h)
                .ok()
                .and_then(|layout| {
                    let mut m = std::mem::zeroed();
                    layout.GetMetrics(&mut m).ok().map(|_| (m.width / 10.0).max(6.0))
                })
        }
        .unwrap_or((model.terminal_font_size * 0.6).max(6.0));
        slots.term_hit_rect = Some(text_area);
        slots.term_cell_size = (char_w, line_h);

        if let Some(term) = model.terminals.get(model.active_term_idx) {
            let vis = term.screen.visible_lines(max_lines);
            let is_empty_placeholder = vis.len() == 1 && vis[0].is_empty();
            if is_empty_placeholder {
                draw_text(
                    rt,
                    "正在等待远端 Shell 输出，可直接键盘输入命令...",
                    &self.fmt_term,
                    text_area,
                    rgb(0x8B, 0x94, 0x9E),
                )?;
            } else {
                let sel_norm = model.term_sel.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
                let sel_bg = rgba(0x3B, 0x82, 0xF6, 0.38);
                for (r_idx, row) in vis.iter().enumerate() {
                    let y0 = text_area.top + (r_idx as f32) * line_h;
                    let y1 = (y0 + line_h).min(text_area.bottom);
                    if y0 >= text_area.bottom {
                        break;
                    }
                    if let Some(((r0, c0), (r1, c1))) = sel_norm {
                        if r_idx >= r0 && r_idx <= r1 {
                            let sc = if r_idx == r0 { c0 } else { 0 };
                            let ec = if r_idx == r1 { c1 } else { row.len().max(sc + 1) };
                            if ec > sc {
                                let sx = text_area.left + (sc as f32) * char_w;
                                let ex = (text_area.left + (ec as f32) * char_w).min(text_area.right);
                                if ex > sx {
                                    fill_rect(rt, d2d_rect(sx, y0, ex, y1), sel_bg)?;
                                }
                            }
                        }
                    }
                    let mut line_str: String = row.iter().collect();
                    if r_idx + 1 == vis.len() {
                        line_str.push('_');
                    }
                    draw_text(
                        rt,
                        &line_str,
                        &self.fmt_term,
                        d2d_rect(text_area.left, y0, text_area.right, y1),
                        rgb(0xE6, 0xED, 0xF3),
                    )?;
                }
            }
        } else {
            draw_text(
                rt,
                "正在建立远程终端会话...",
                &self.fmt_term,
                text_area,
                rgb(0x8B, 0x94, 0x9E),
            )?;
        }
        Ok((zones, slots))
    }

    fn render_portmap_tab(
        &self,
        rt: &ID2D1HwndRenderTarget,
        area: D2D_RECT_F,
        model: &ToolsWindowModel<'_>,
        p: &Palette,
        zones: &mut Vec<ToolsHitZone>,
    ) -> windows::core::Result<ToolsEditSlots> {
        let form_h = 108.0_f32;
        let form_rect = d2d_rect(area.left, area.top, area.right, area.top + form_h);
        draw_card_surface(rt, form_rect, 10.0, p)?;
        draw_text(
            rt,
            "新建 TCP 端口映射（本机 127.0.0.1:本地端口  →  远端 目标地址:目标端口）",
            &self.fmt_small,
            d2d_rect(form_rect.left + 14.0, form_rect.top + 10.0, form_rect.right - 14.0, form_rect.top + 28.0),
            p.text_primary,
        )?;

        let label_y = form_rect.top + 34.0;
        let y = form_rect.top + 54.0;
        let avail = (form_rect.right - form_rect.left) - 168.0;
        let w_name = (avail * 0.25).max(90.0);
        let w_lport = (avail * 0.18).max(75.0);
        let w_taddr = (avail * 0.30).max(110.0);
        let w_tport = (avail * 0.18).max(75.0);
        let mut x = form_rect.left + 14.0;

        let mut slots = ToolsEditSlots::default();
        draw_text(rt, "规则名称", &self.fmt_small, d2d_rect(x, label_y, x + w_name, label_y + 18.0), p.text_secondary)?;
        slots.port_name = Some(self.draw_inline_edit_box(rt, x, y, w_name, p)?);
        x += w_name + 10.0;
        draw_text(rt, "本地端口", &self.fmt_small, d2d_rect(x, label_y, x + w_lport, label_y + 18.0), p.text_secondary)?;
        slots.port_local = Some(self.draw_inline_edit_box(rt, x, y, w_lport, p)?);
        x += w_lport + 10.0;
        draw_text(rt, "远端目标地址", &self.fmt_small, d2d_rect(x, label_y, x + w_taddr, label_y + 18.0), p.text_secondary)?;
        slots.port_target_addr = Some(self.draw_inline_edit_box(rt, x, y, w_taddr, p)?);
        x += w_taddr + 10.0;
        draw_text(rt, "远端端口", &self.fmt_small, d2d_rect(x, label_y, x + w_tport, label_y + 18.0), p.text_secondary)?;
        slots.port_target_port = Some(self.draw_inline_edit_box(rt, x, y, w_tport, p)?);

        self.draw_tool_btn(
            rt,
            ToolsHitRegion::PortAddRule,
            "+ 添加映射",
            d2d_rect(form_rect.right - 116.0, y, form_rect.right - 14.0, y + 36.0),
            true,
            false,
            model.hovered,
            model.pressed,
            p,
            zones,
        )?;

        let list_rect = d2d_rect(area.left, area.top + form_h + 12.0, area.right, area.bottom);
        draw_card_surface(rt, list_rect, 10.0, p)?;
        draw_text(
            rt,
            &format!("映射规则 ({})", model.port_rules.len()),
            &self.fmt_h2,
            d2d_rect(list_rect.left + 14.0, list_rect.top + 12.0, list_rect.right - 14.0, list_rect.top + 36.0),
            p.text_primary,
        )?;

        if model.port_rules.is_empty() {
            draw_text(
                rt,
                "暂无端口映射规则，可在上方填写本机端口与远端目标端口后点击「+ 添加映射」。",
                &self.fmt_small,
                d2d_rect(list_rect.left + 14.0, list_rect.top + 48.0, list_rect.right - 14.0, list_rect.top + 76.0),
                p.text_secondary,
            )?;
        } else {
            let mut ry = list_rect.top + 46.0;
            for rule in model.port_rules {
                if ry + 42.0 > list_rect.bottom - 8.0 {
                    break;
                }
                let row = d2d_rect(list_rect.left + 12.0, ry, list_rect.right - 12.0, ry + 40.0);
                fill_rounded(rt, row, 8.0, p.input_bg)?;

                let status_label = match rule.status {
                    PortMapStatus::Ok => "监听中",
                    PortMapStatus::Pending => "已暂停",
                    PortMapStatus::Fail => "异常",
                };
                let status_color = match rule.status {
                    PortMapStatus::Ok => p.online,
                    PortMapStatus::Pending => p.offline,
                    PortMapStatus::Fail => p.danger,
                };
                fill_rounded(rt, d2d_rect(row.left + 12.0, row.top + 16.0, row.left + 20.0, row.top + 24.0), 4.0, status_color)?;
                let summary = format!(
                    "{}   ·   127.0.0.1:{} → {}:{}   ·   {status_label}   ·   连接 {} · ↑{} ↓{}",
                    rule.name,
                    rule.local_port,
                    rule.target_addr,
                    rule.target_port,
                    rule.active_conns,
                    format_bytes(rule.bytes_tx),
                    format_bytes(rule.bytes_rx)
                );
                draw_text(
                    rt,
                    &summary,
                    &self.fmt_small_ellipsis,
                    d2d_rect(row.left + 28.0, row.top + 10.0, row.right - 166.0, row.bottom - 6.0),
                    p.text_primary,
                )?;
                self.draw_tool_btn(
                    rt,
                    ToolsHitRegion::PortToggleRule(rule.id),
                    if rule.enabled { "暂停" } else { "启用" },
                    d2d_rect(row.right - 156.0, row.top + 6.0, row.right - 88.0, row.bottom - 6.0),
                    !rule.enabled,
                    false,
                    model.hovered,
                    model.pressed,
                    p,
                    zones,
                )?;
                self.draw_tool_btn(
                    rt,
                    ToolsHitRegion::PortDeleteRule(rule.id),
                    "删除",
                    d2d_rect(row.right - 80.0, row.top + 6.0, row.right - 12.0, row.bottom - 6.0),
                    false,
                    true,
                    model.hovered,
                    model.pressed,
                    p,
                    zones,
                )?;
                ry += 48.0;
            }
        }
        Ok(slots)
    }

    fn draw_inline_edit_box(
        &self,
        rt: &ID2D1HwndRenderTarget,
        x: f32,
        y: f32,
        w: f32,
        p: &Palette,
    ) -> windows::core::Result<EditSlot> {
        let box_rect = d2d_rect(x, y, x + w, y + 34.0);
        fill_rounded(rt, box_rect, 8.0, p.input_bg)?;
        stroke_rounded(rt, box_rect, 8.0, 1.0, p.stroke)?;
        Ok(EditSlot {
            x: (x + 8.0).round() as i32,
            y: (y + 7.0).round() as i32,
            w: (w - 16.0).max(20.0).round() as i32,
            h: 20,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_tool_btn(
        &self,
        rt: &ID2D1HwndRenderTarget,
        region: ToolsHitRegion,
        label: &str,
        rect: D2D_RECT_F,
        primary: bool,
        danger: bool,
        hovered: Option<ToolsHitRegion>,
        pressed: Option<ToolsHitRegion>,
        p: &Palette,
        zones: &mut Vec<ToolsHitZone>,
    ) -> windows::core::Result<()> {
        let is_hov = hovered == Some(region);
        let is_pre = pressed == Some(region);
        let bg = if danger {
            if is_hov || is_pre { p.danger_hover } else { p.danger }
        } else if primary {
            if is_hov || is_pre { p.brand_hover } else { p.brand }
        } else if is_pre || is_hov {
            p.hover
        } else {
            p.panel
        };
        let fg: D2D1_COLOR_F = if primary || danger {
            rgb(255, 255, 255)
        } else {
            p.text_primary
        };
        fill_rounded(rt, rect, 7.0, bg)?;
        if !primary && !danger {
            stroke_rounded(rt, rect, 7.0, 1.0, p.stroke)?;
        }
        draw_text(rt, label, &self.fmt_small_center, rect, fg)?;
        zones.push(ToolsHitZone { id: region, rect });
        Ok(())
    }
}

fn map_caption_hit(reg: Option<ToolsHitRegion>) -> Option<HitRegion> {
    match reg {
        Some(ToolsHitRegion::BtnWinMin) => Some(HitRegion::BtnWinMin),
        Some(ToolsHitRegion::BtnWinMax) => Some(HitRegion::BtnWinMax),
        Some(ToolsHitRegion::BtnWinClose) => Some(HitRegion::BtnWinClose),
        _ => None,
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}
