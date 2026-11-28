//! eGUI application window and state container for rust-md-viewer (py-md-view parity).

use eframe::egui;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::cli::Args;
use crate::config::{
    font_label, load_prefs, prefs_path, resolve_font, resolve_style, style_label, FONTS, STYLES,
};
use crate::documents::{classify, parse_delimited, read_text, Kind};
use crate::find::find_matches;
use crate::markdown_render::render_markdown;
use crate::mermaid_render::render_mermaid;
use crate::shortcuts::{match_shortcut, Action, KeyCode};
use crate::sidebar::{get_filesystem_roots, list_directory, SidebarEntry};
use crate::tabs::TabManager;
use crate::watcher::FileState;
use crate::zoom::ZoomManager;

pub struct ViewerApp {
    tabs: TabManager,
    zoom: ZoomManager,
    prefs: crate::config::Prefs,
    style: &'static str,
    font: &'static str,
    sidebar_open: bool,
    find_open: bool,
    find_query: String,
    current_content: String,
    current_toc: String,
    current_kind: Kind,
    current_image_path: Option<PathBuf>,
    image_texture: Option<egui::TextureHandle>,
    _file_state: Option<FileState>,
    expanded_paths: HashSet<PathBuf>,
}

impl ViewerApp {
    pub fn new(args: Args) -> Self {
        let prefs_file = prefs_path();
        let loaded_prefs = load_prefs(&prefs_file);
        let style = resolve_style(args.style.as_deref(), &loaded_prefs);
        let font = resolve_font(None, &loaded_prefs);

        let initial_path = args
            .paths
            .first()
            .cloned()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

        let sidebar_root = if initial_path.is_dir() {
            Some(initial_path.clone())
        } else {
            initial_path.parent().map(PathBuf::from)
        };

        let file_path = if initial_path.is_dir() {
            initial_path.join("README.md")
        } else {
            initial_path
        };

        let tabs = TabManager::new(file_path.clone());
        let _file_state = Some(FileState::inspect(&file_path));

        let current_kind = classify(&file_path);
        let (current_content, current_toc) = Self::load_and_render(&file_path, current_kind);
        let current_image_path =
            matches!(current_kind, Kind::Raster | Kind::Svg).then_some(file_path);

        let mut expanded_paths = HashSet::new();
        if let Some(ref root) = sidebar_root {
            expanded_paths.insert(root.clone());
        }

        Self {
            tabs,
            zoom: ZoomManager::new(),
            prefs: loaded_prefs,
            style,
            font,
            sidebar_open: true,
            find_open: false,
            find_query: String::new(),
            current_content,
            current_toc,
            current_kind,
            current_image_path,
            image_texture: None,
            _file_state,
            expanded_paths,
        }
    }

    fn load_and_render(path: &Path, kind: Kind) -> (String, String) {
        match kind {
            Kind::Markdown => {
                if let Ok(text) = read_text(path) {
                    render_markdown(&text)
                } else {
                    (
                        "Error reading markdown file.".to_string(),
                        String::new(),
                    )
                }
            }
            Kind::Mermaid => {
                if let Ok(text) = read_text(path) {
                    (render_mermaid(&text), String::new())
                } else {
                    (
                        "Error reading mermaid file.".to_string(),
                        String::new(),
                    )
                }
            }
            Kind::Csv => {
                if let Ok(text) = read_text(path) {
                    let (rows, delim, truncated) = parse_delimited(&text, ".csv");
                    let mut plain = format!("{} rows x {} columns (delimiter: '{}')\n\n", rows.len(), rows.first().map_or(0, |r| r.len()), delim);
                    for r in rows.iter().take(200) {
                        plain.push_str(&r.join("\t"));
                        plain.push('\n');
                    }
                    if truncated {
                        plain.push_str("\n(Truncated at 5,000 rows)");
                    }
                    (plain, String::new())
                } else {
                    ("Error reading CSV file.".to_string(), String::new())
                }
            }
            Kind::Text => {
                if let Ok(text) = read_text(path) {
                    (text, String::new())
                } else {
                    ("Error reading text file.".to_string(), String::new())
                }
            }
            Kind::Svg | Kind::Raster => (
                format!("Image: {}", path.display()),
                String::new(),
            ),
        }
    }

    fn update_active_tab(&mut self) {
        if let Some(tab) = self.tabs.active_tab() {
            let path = tab.path.clone();
            let kind = classify(&path);
            let (content, toc) = Self::load_and_render(&path, kind);
            self.current_content = content;
            self.current_toc = toc;
            self.current_kind = kind;
            self.current_image_path =
                matches!(kind, Kind::Raster | Kind::Svg).then_some(path.clone());
            self.image_texture = None;
            self._file_state = Some(FileState::inspect(&path));
        }
    }

    fn save_preferences(&mut self) {
        let prefs_file = prefs_path();
        self.prefs
            .insert("style".to_string(), serde_json::json!(self.style));
        self.prefs
            .insert("font".to_string(), serde_json::json!(self.font));
        self.prefs
            .insert("zoom".to_string(), serde_json::json!(self.zoom.current()));
        crate::config::save_prefs(&prefs_file, &self.prefs);
    }

    fn load_texture(&mut self, ctx: &egui::Context) {
        if self.image_texture.is_none() {
            if let Some(path) = &self.current_image_path {
                if let Ok(img) = image::open(path) {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let pixels = rgba.into_raw();
                    let color_image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
                    let texture = ctx.load_texture(
                        path.to_string_lossy(),
                        color_image,
                        egui::TextureOptions::default(),
                    );
                    self.image_texture = Some(texture);
                }
            }
        }
    }

    fn render_tree_entry(&mut self, ui: &mut egui::Ui, entry: &SidebarEntry) {
        if entry.is_dir {
            let id = ui.make_persistent_id(&entry.path);
            let is_expanded = self.expanded_paths.contains(&entry.path);

            let header_res = ui.horizontal(|ui| {
                let arrow = if is_expanded { "▼" } else { "▶" };
                if ui.small_button(arrow).clicked() {
                    if is_expanded {
                        self.expanded_paths.remove(&entry.path);
                    } else {
                        self.expanded_paths.insert(entry.path.clone());
                    }
                }
                if ui.selectable_label(false, format!("📁 {}", entry.name)).clicked() {
                    if is_expanded {
                        self.expanded_paths.remove(&entry.path);
                    } else {
                        self.expanded_paths.insert(entry.path.clone());
                    }
                }
            });

            if is_expanded {
                ui.indent(id, |ui| {
                    let children = list_directory(&entry.path, &self.expanded_paths, 10, 0);
                    for child in children {
                        self.render_tree_entry(ui, &child);
                    }
                });
            }
            let _ = header_res;
        } else {
            if ui.selectable_label(false, format!("📄 {}", entry.name)).clicked() {
                self.tabs.open_tab(entry.path.clone());
                self.update_active_tab();
            }
        }
    }
}

impl eframe::App for ViewerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Apply zoom as pixels_per_point
        ctx.set_pixels_per_point(self.zoom.current() as f32);

        // Apply Style theme to egui visuals
        match self.style {
            "light" => ctx.set_visuals(egui::Visuals::light()),
            "dark" => ctx.set_visuals(egui::Visuals::dark()),
            "github" | "github-ext" => {
                let mut vis = egui::Visuals::light();
                vis.window_fill = egui::Color32::from_rgb(255, 255, 255);
                vis.panel_fill = egui::Color32::from_rgb(246, 248, 250);
                ctx.set_visuals(vis);
            }
            _ => ctx.set_visuals(egui::Visuals::dark()),
        }

        let scroll_delta = ctx.input(|i| i.smooth_scroll_delta.y);
        if ctx.input(|i| i.modifiers.ctrl) && scroll_delta != 0.0 {
            if scroll_delta > 0.0 {
                self.zoom.zoom_in();
            } else {
                self.zoom.zoom_out();
            }
            self.save_preferences();
        }

        ctx.input(|i| {
            let ctrl = i.modifiers.ctrl;
            let shift = i.modifiers.shift;
            let alt = i.modifiers.alt;

            for event in &i.events {
                if let egui::Event::Key {
                    key, pressed: true, ..
                } = event
                {
                    let code = match key {
                        egui::Key::F5 => KeyCode::F5,
                        egui::Key::Plus | egui::Key::Equals => KeyCode::Plus,
                        egui::Key::Minus => KeyCode::Minus,
                        egui::Key::Num0 => KeyCode::Zero,
                        egui::Key::F => KeyCode::Char('f'),
                        egui::Key::D => KeyCode::Char('d'),
                        egui::Key::B => KeyCode::Char('b'),
                        egui::Key::Num1 => KeyCode::Char('1'),
                        egui::Key::Num2 => KeyCode::Char('2'),
                        egui::Key::Num3 => KeyCode::Char('3'),
                        egui::Key::Num4 => KeyCode::Char('4'),
                        egui::Key::Num5 => KeyCode::Char('5'),
                        egui::Key::Num6 => KeyCode::Char('6'),
                        egui::Key::Num7 => KeyCode::Char('7'),
                        egui::Key::Num8 => KeyCode::Char('8'),
                        _ => continue,
                    };

                    if let Some(action) = match_shortcut(ctrl, shift, alt, code) {
                        match action {
                            Action::ZoomIn => {
                                self.zoom.zoom_in();
                                self.save_preferences();
                            }
                            Action::ZoomOut => {
                                self.zoom.zoom_out();
                                self.save_preferences();
                            }
                            Action::ZoomReset => {
                                self.zoom.reset();
                                self.save_preferences();
                            }
                            Action::Find => {
                                self.find_open = !self.find_open;
                            }
                            Action::Refresh => {
                                self.update_active_tab();
                            }
                            Action::ToggleSidebar => {
                                self.sidebar_open = !self.sidebar_open;
                            }
                            Action::ToggleStyle => {
                                let pos = STYLES.iter().position(|&s| s == self.style).unwrap_or(0);
                                self.style = STYLES[(pos + 1) % STYLES.len()];
                                self.save_preferences();
                            }
                            Action::SetStyle(idx) => {
                                if let Some(&s) = STYLES.get(idx) {
                                    self.style = s;
                                    self.save_preferences();
                                }
                            }
                            Action::SetFont(idx) => {
                                if let Some(&f) = FONTS.get(idx) {
                                    self.font = f;
                                    self.save_preferences();
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        });

        // Top Menu Bar: icon-only buttons, right-aligned zoom, style, font
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("◀").on_hover_text("Back").clicked() && self.tabs.back().is_some() {
                    self.update_active_tab();
                }
                if ui.button("▶").on_hover_text("Forward").clicked()
                    && self.tabs.forward().is_some()
                {
                    self.update_active_tab();
                }
                ui.separator();
                if ui.button("📁").on_hover_text("Toggle Sidebar").clicked() {
                    self.sidebar_open = !self.sidebar_open;
                }
                if ui.button("🔍").on_hover_text("Find (Ctrl+F)").clicked() {
                    self.find_open = !self.find_open;
                }
                if ui.button("🔄").on_hover_text("Refresh (F5)").clicked() {
                    self.update_active_tab();
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    egui::ComboBox::from_id_salt("font_selector")
                        .selected_text(font_label(self.font))
                        .show_ui(ui, |ui| {
                            for &f in FONTS {
                                if ui
                                    .selectable_value(&mut self.font, f, font_label(f))
                                    .clicked()
                                {
                                    self.save_preferences();
                                }
                            }
                        });
                    ui.label("Font:");

                    ui.separator();

                    egui::ComboBox::from_id_salt("style_selector")
                        .selected_text(style_label(self.style))
                        .show_ui(ui, |ui| {
                            for &s in STYLES {
                                if ui
                                    .selectable_value(&mut self.style, s, style_label(s))
                                    .clicked()
                                {
                                    self.save_preferences();
                                }
                            }
                        });
                    ui.label("Style:");

                    ui.separator();

                    if ui.button("➕").on_hover_text("Zoom In").clicked() {
                        self.zoom.zoom_in();
                        self.save_preferences();
                    }
                    ui.label(format!("{:.0}%", self.zoom.current() * 100.0));
                    if ui.button("➖").on_hover_text("Zoom Out").clicked() {
                        self.zoom.zoom_out();
                        self.save_preferences();
                    }
                });
            });
        });

        // Tabs Bar
        egui::TopBottomPanel::top("tabs_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let tabs_list: Vec<_> = self
                    .tabs
                    .tabs()
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (i, t.title.clone()))
                    .collect();
                let active_idx = self.tabs.active_index();
                for (i, title) in tabs_list {
                    let selected = i == active_idx;
                    if ui.selectable_label(selected, title).clicked() {
                        let target_path = self.tabs.tabs()[i].path.clone();
                        self.tabs.open_tab(target_path);
                        self.update_active_tab();
                    }
                }
            });
        });

        // Sidebar Panel: Open Documents (top) + Real File Explorer (below)
        if self.sidebar_open {
            egui::SidePanel::left("sidebar_panel").show(ctx, |ui| {
                ui.heading("Open Documents");
                let tabs_snapshot: Vec<_> = self
                    .tabs
                    .tabs()
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (i, t.title.clone(), t.path.clone()))
                    .collect();
                let active_idx = self.tabs.active_index();
                for (i, title, path) in tabs_snapshot {
                    let selected = i == active_idx;
                    ui.horizontal(|ui| {
                        if ui.selectable_label(selected, title).clicked() {
                            self.tabs.open_tab(path);
                            self.update_active_tab();
                        }
                        if ui.small_button("×").clicked() {
                            self.tabs.close_tab(i);
                            self.update_active_tab();
                        }
                    });
                }

                ui.separator();
                ui.heading("File Explorer");
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let roots = get_filesystem_roots();
                    for root in roots {
                        let root_entry = SidebarEntry {
                            path: root.clone(),
                            name: root.to_string_lossy().into_owned(),
                            is_dir: true,
                            expanded: self.expanded_paths.contains(&root),
                            children: None,
                        };
                        self.render_tree_entry(ui, &root_entry);
                    }
                });
            });
        }

        // Find Bar Panel
        if self.find_open {
            egui::TopBottomPanel::top("find_bar").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Find:");
                    ui.text_edit_singleline(&mut self.find_query);
                    if !self.find_query.is_empty() {
                        let matches = find_matches(&self.current_content, &self.find_query);
                        ui.label(format!("{} matches", matches.len()));
                    }
                    if ui.button("Close").clicked() {
                        self.find_open = false;
                    }
                });
            });
        }

        // Central Document View Panel (Clean markdown layout for egui)
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                if matches!(self.current_kind, Kind::Raster | Kind::Svg) {
                    self.load_texture(ctx);
                    if let Some(texture) = &self.image_texture {
                        let size = texture.size_vec2() * self.zoom.current() as f32;
                        ui.image((texture.id(), size));
                    } else {
                        ui.label("Failed to load image texture.");
                    }
                } else {
                    for line in self.current_content.lines() {
                        let trimmed = line.trim();
                        if trimmed.starts_with("# ") {
                            ui.heading(trimmed.strip_prefix("# ").unwrap_or(trimmed));
                        } else if trimmed.starts_with("## ") {
                            ui.heading(trimmed.strip_prefix("## ").unwrap_or(trimmed));
                        } else if trimmed.starts_with("### ") {
                            ui.heading(trimmed.strip_prefix("### ").unwrap_or(trimmed));
                        } else if trimmed.starts_with("- ") || trimmed.starts_with("* ") {
                            ui.horizontal(|ui| {
                                ui.label("•");
                                ui.label(trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")).unwrap_or(trimmed));
                            });
                        } else if trimmed.is_empty() {
                            ui.add_space(4.0);
                        } else {
                            let cleaned = strip_html_tags(trimmed);
                            if !cleaned.is_empty() {
                                ui.label(cleaned);
                            }
                        }
                    }
                }
            });
        });
    }
}

fn strip_html_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        if c == '<' {
            in_tag = true;
        } else if c == '>' {
            in_tag = false;
        } else if !in_tag {
            out.push(c);
        }
    }
    out
}
