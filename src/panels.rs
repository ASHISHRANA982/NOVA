//! Vault, Protection manager and Settings screens.
use std::path::PathBuf;

use egui::{vec2, Align, Button, Color32, ComboBox, Layout, RichText, ScrollArea, Slider, TextEdit, Ui};

use crate::app::{Act, AshishApp, Tab};
use crate::config;
use crate::fsops;
use crate::protect;
use crate::theme::{self, pal};
use crate::updater;
use crate::util;
use crate::widgets;

fn hash_pw(salt: &str, pw: &str) -> String {
    blake3::hash(format!("{salt}:{pw}:ashish-explorer").as_bytes()).to_hex().to_string()
}

fn new_salt() -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    util::hex(&blake3::hash(format!("{n}-{:p}", &n).as_bytes()).as_bytes()[..16])
}

fn pw_field(ui: &mut Ui, text: &mut String, hint: &str) -> egui::Response {
    ui.add(TextEdit::singleline(text).password(true).hint_text(hint).desired_width(320.0).margin(vec2(12.0, 10.0)))
}

impl AshishApp {
    pub(crate) fn vault_ui(&mut self, ui: &mut Ui) {
        let dark = self.cfg.dark;
        let p = pal(dark);
        ui.label(RichText::new("🔒 Private Vault").size(26.0).strong());
        ui.label(RichText::new("Create hidden folders inside any existing folder. They open only after you enter your vault password.").color(p.dim));
        ui.add_space(10.0);
        let has_pw = !self.cfg.vault_hash.is_empty();

        if !has_pw {
            theme::card_frame(dark).show(ui, |ui| {
                ui.set_max_width(520.0);
                ui.label(RichText::new("Step 1 - set your vault password (once)").strong().size(17.0));
                ui.label(RichText::new("Choose something you will remember. It cannot be recovered if you forget it.").color(p.dim));
                ui.add_space(6.0);
                pw_field(ui, &mut self.vault_pw, "New password (min 4 characters)");
                pw_field(ui, &mut self.vault_pw2, "Repeat password");
                if widgets::primary_button(ui, "Set password", true).clicked() {
                    if self.vault_pw.len() < 4 {
                        self.vault_msg = "Password must be at least 4 characters.".into();
                    } else if self.vault_pw != self.vault_pw2 {
                        self.vault_msg = "Passwords do not match.".into();
                    } else {
                        let salt = new_salt();
                        self.cfg.vault_hash = hash_pw(&salt, &self.vault_pw);
                        self.cfg.vault_salt = salt;
                        config::save(&self.cfg);
                        self.vault_unlocked = true;
                        self.vault_pw.clear();
                        self.vault_pw2.clear();
                        self.vault_msg = "Password saved. Vault unlocked.".into();
                    }
                }
            });
        } else if !self.vault_unlocked {
            theme::card_frame(dark).show(ui, |ui| {
                ui.set_max_width(520.0);
                ui.label(RichText::new("Vault is locked").strong().size(17.0));
                let r = pw_field(ui, &mut self.vault_pw, "Vault password");
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if widgets::primary_button(ui, "Unlock", true).clicked() || enter {
                    if hash_pw(&self.cfg.vault_salt, &self.vault_pw) == self.cfg.vault_hash {
                        self.vault_unlocked = true;
                        self.vault_msg.clear();
                    } else {
                        self.vault_msg = "Wrong password.".into();
                    }
                    self.vault_pw.clear();
                }
            });
        } else {
            self.vault_unlocked_ui(ui);
        }
        if !self.vault_msg.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new(&self.vault_msg).color(theme::ORANGE));
        }
        ui.add_space(10.0);
        ui.label(RichText::new("Note: vault folders are hidden and locked inside Ashish Explorer. Their files are not encrypted, so other programs can still read them if someone knows the path.").size(12.0).color(p.dim));
    }

    fn vault_unlocked_ui(&mut self, ui: &mut Ui) {
        let dark = self.cfg.dark;
        let p = pal(dark);
        let target = self.vault_target.clone().unwrap_or_else(|| self.ex.cwd.clone());
        let mut open: Option<PathBuf> = None;
        let mut remove: Option<usize> = None;
        theme::card_frame(dark).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("🔓 Unlocked").strong().color(theme::ACCENT).size(17.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Lock now").clicked() {
                        self.vault_unlocked = false;
                    }
                });
            });
            ui.add_space(6.0);
            ui.label(RichText::new("Create a new hidden folder inside:").strong());
            ui.horizontal(|ui| {
                let shown = if target.as_os_str().is_empty() { "(open a folder in Explorer first)".to_string() } else { target.display().to_string() };
                ui.label(RichText::new(shown).color(p.dim));
                if ui.button("Use current Explorer folder").clicked() {
                    self.vault_target = Some(self.ex.cwd.clone());
                }
            });
            ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(&mut self.vault_name).desired_width(260.0).margin(vec2(12.0, 10.0)));
                if widgets::primary_button(ui, "🔒 Create hidden folder", !target.as_os_str().is_empty()).clicked() {
                    let name = self.vault_name.trim().to_string();
                    if name.is_empty() {
                        self.vault_msg = "Enter a folder name.".into();
                    } else {
                        match fsops::create_folder(&target, &name) {
                            Ok(path) => {
                                fsops::set_hidden_system(&path);
                                self.cfg.vaults.push(path);
                                config::save(&self.cfg);
                                self.vault_msg = format!("Created hidden folder '{name}'.");
                            }
                            Err(e) => self.vault_msg = e,
                        }
                    }
                }
            });
            let sel = self.ex.selected_paths();
            if sel.len() == 1 && sel[0].is_dir() && !self.cfg.vaults.contains(&sel[0]) {
                if ui.button(format!("Make '{}' (selected in Explorer) private", sel[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())).clicked() {
                    fsops::set_hidden_system(&sel[0]);
                    self.cfg.vaults.push(sel[0].clone());
                    config::save(&self.cfg);
                    self.ex.refresh();
                }
            }
        });
        ui.add_space(8.0);
        theme::card_frame(dark).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Your private folders").strong().size(16.0));
            if self.cfg.vaults.is_empty() {
                ui.label(RichText::new("None yet.").color(p.dim));
            }
            ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for (i, v) in self.cfg.vaults.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("🔒").size(22.0));
                        ui.vertical(|ui| {
                            ui.label(RichText::new(v.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).strong());
                            ui.label(RichText::new(v.display().to_string()).size(12.0).color(p.dim));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Remove from vault").on_hover_text("Makes the folder visible again").clicked() {
                                remove = Some(i);
                            }
                            if widgets::primary_button(ui, "Open", true).clicked() {
                                open = Some(v.clone());
                            }
                        });
                    });
                    ui.separator();
                }
            });
        });
        ui.add_space(8.0);
        ui.collapsing("Change vault password", |ui| {
            pw_field(ui, &mut self.vault_old, "Current password");
            pw_field(ui, &mut self.vault_pw, "New password");
            if ui.button("Change password").clicked() {
                if hash_pw(&self.cfg.vault_salt, &self.vault_old) != self.cfg.vault_hash {
                    self.vault_msg = "Current password is wrong.".into();
                } else if self.vault_pw.len() < 4 {
                    self.vault_msg = "New password must be at least 4 characters.".into();
                } else {
                    let salt = new_salt();
                    self.cfg.vault_hash = hash_pw(&salt, &self.vault_pw);
                    self.cfg.vault_salt = salt;
                    config::save(&self.cfg);
                    self.vault_msg = "Password changed.".into();
                }
                self.vault_old.clear();
                self.vault_pw.clear();
            }
        });
        if let Some(i) = remove {
            let v = self.cfg.vaults.remove(i);
            fsops::clear_hidden_system(&v);
            config::save(&self.cfg);
        }
        if let Some(v) = open {
            self.tab = Tab::Explorer;
            self.ex.blocked.clear();
            self.ex.navigate(v);
        }
    }

    pub(crate) fn protection_ui(&mut self, ui: &mut Ui) {
        let dark = self.cfg.dark;
        let p = pal(dark);
        let mut changed = false;
        ui.label(RichText::new("🛡 Protection Manager").size(26.0).strong());
        ui.label(RichText::new("Choose what is protected. Deleting, moving or renaming a protected item shows a permission window with full details.").color(p.dim));
        ui.add_space(10.0);
        theme::card_frame(dark).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("🪟").size(34.0));
                ui.vertical(|ui| {
                    ui.label(RichText::new("Windows & system files").strong().size(17.0));
                    ui.label(RichText::new("Windows folder, Program Files, ProgramData, drive roots, your user profile, pagefile/hiberfil and files marked 'System'.").size(12.5).color(p.dim));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    changed |= ui.checkbox(&mut self.cfg.protect_system, "Protected").changed();
                });
            });
        });
        ui.add_space(8.0);
        theme::card_frame(dark).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Your sensitive files and folders").strong().size(17.0));
            ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(&mut self.protect_input).hint_text("Paste a file or folder path").desired_width(420.0).margin(vec2(12.0, 10.0)));
                if widgets::primary_button(ui, "➕ Add", true).clicked() {
                    let pb = PathBuf::from(self.protect_input.trim().trim_matches('"'));
                    if pb.exists() {
                        if !self.cfg.protected.contains(&pb) {
                            self.cfg.protected.push(pb);
                            changed = true;
                        }
                        self.protect_input.clear();
                    } else {
                        self.vault_msg = "That path does not exist.".into();
                    }
                }
                let sel = self.ex.selected_paths();
                if ui.add_enabled(!sel.is_empty(), Button::new("Add selected from Explorer")).clicked() {
                    for s in sel {
                        if !self.cfg.protected.contains(&s) {
                            self.cfg.protected.push(s);
                        }
                    }
                    changed = true;
                }
            });
            ui.add_space(6.0);
            let mut remove: Option<usize> = None;
            if self.cfg.protected.is_empty() {
                ui.label(RichText::new("Nothing added yet. Right-click any file or folder -> Mark as sensitive.").color(p.dim));
            }
            ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                for (i, s) in self.cfg.protected.iter().enumerate() {
                    let meta = std::fs::metadata(s).ok();
                    let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(if is_dir { "📁" } else { "📄" }).size(34.0));
                        ui.vertical(|ui| {
                            ui.label(RichText::new(s.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| s.display().to_string())).strong().size(15.5));
                            ui.label(RichText::new(s.display().to_string()).size(12.0).color(p.dim));
                            let sz = if is_dir { "Folder".to_string() } else { util::human_size(meta.as_ref().map(|m| m.len()).unwrap_or(0)) };
                            ui.label(RichText::new(format!("{sz}  ·  modified {}", util::fmt_time(meta.and_then(|m| m.modified().ok())))).size(12.0).color(p.dim));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Remove protection").clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                    ui.separator();
                }
            });
            if let Some(i) = remove {
                self.cfg.protected.remove(i);
                changed = true;
            }
        });
        if !self.vault_msg.is_empty() {
            ui.label(RichText::new(&self.vault_msg).color(theme::ORANGE));
        }
        if changed {
            config::save(&self.cfg);
        }
        let _ = protect::Level::High;
    }

    pub(crate) fn settings_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let dark = self.cfg.dark;
        let p = pal(dark);
        let mut changed = false;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.label(RichText::new("⚙ Settings").size(26.0).strong());
            ui.add_space(8.0);

            theme::card_frame(dark).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Start page - default drive").strong().size(17.0));
                ui.label(RichText::new("Pick a drive and Quick access will show that drive's Downloads, Documents, Pictures, Videos... folders.").color(p.dim));
                let cur = self.cfg.default_drive.clone();
                let label = cur.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "None (use my user folders)".into());
                ComboBox::from_id_salt("defdrive").width(320.0).selected_text(label).show_ui(ui, |ui| {
                    if ui.selectable_label(cur.is_none(), "None (use my user folders)").clicked() {
                        self.cfg.default_drive = None;
                        changed = true;
                    }
                    for d in &self.drives {
                        if ui.selectable_label(cur.as_ref() == Some(&d.mount), d.display()).clicked() {
                            self.cfg.default_drive = Some(d.mount.clone());
                            changed = true;
                        }
                    }
                });
                if let Some(d) = &self.cfg.default_drive {
                    let missing: Vec<&str> = ["Downloads", "Documents", "Pictures", "Videos", "Music"].into_iter().filter(|n| !d.join(n).is_dir()).collect();
                    if !missing.is_empty() && ui.button(format!("Create missing folders on {} ({})", d.display(), missing.join(", "))).clicked() {
                        for n in &missing {
                            let _ = std::fs::create_dir_all(d.join(n));
                        }
                        changed = true;
                    }
                }
            });
            ui.add_space(8.0);
            theme::card_frame(dark).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Appearance").strong().size(17.0));
                ui.horizontal(|ui| {
                    ui.label("Theme");
                    changed |= ui.selectable_value(&mut self.cfg.dark, true, "🌙 Dark").changed();
                    changed |= ui.selectable_value(&mut self.cfg.dark, false, "☀ Light").changed();
                });
                ui.horizontal(|ui| {
                    ui.label("Interface size");
                    changed |= ui.add(Slider::new(&mut self.cfg.zoom, 0.8..=1.6).show_value(true)).changed();
                });
                ui.horizontal(|ui| {
                    ui.label("Icon size");
                    changed |= ui.selectable_value(&mut self.cfg.icon_size, 0, "Small").changed();
                    changed |= ui.selectable_value(&mut self.cfg.icon_size, 1, "Medium").changed();
                    changed |= ui.selectable_value(&mut self.cfg.icon_size, 2, "Large").changed();
                });
                changed |= ui.checkbox(&mut self.cfg.grid_view, "Use large icon grid view by default").changed();
            });
            ui.add_space(8.0);
            theme::card_frame(dark).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Explorer").strong().size(17.0));
                if ui.checkbox(&mut self.cfg.show_hidden, "Show hidden items").changed() {
                    self.ex.show_hidden = self.cfg.show_hidden;
                    self.ex.refresh();
                    changed = true;
                }
                changed |= ui.checkbox(&mut self.cfg.show_preview, "Show preview pane").changed();
                if ui.button("🖥 Create desktop shortcut (with logo)").clicked() {
                    match fsops::create_desktop_shortcut() {
                        Ok(()) => self.toast("Desktop shortcut created"),
                        Err(e) => self.vault_msg = e,
                    }
                }
            });
            ui.add_space(8.0);
            theme::card_frame(dark).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Updates").strong().size(17.0));
                ui.label(format!("Installed version: v{}", updater::CURRENT));
                let st = self.upd.state.lock().unwrap().clone();
                let txt = match st {
                    updater::State::UpToDate => "You are up to date.".to_string(),
                    updater::State::Available { version, .. } => format!("Version {version} is available (see the bottom bar)."),
                    updater::State::Error(e) => e,
                    updater::State::Checking => "Checking...".into(),
                    _ => String::new(),
                };
                if !txt.is_empty() {
                    ui.label(RichText::new(txt).color(p.dim));
                }
                if ui.button("Check for updates").clicked() {
                    self.upd.check(ctx);
                }
            });
            ui.add_space(8.0);
            ui.label(RichText::new(format!("Ashish Explorer v{}  ·  created by Ashish Rana", updater::CURRENT)).color(p.dim));
            if !self.vault_msg.is_empty() {
                ui.label(RichText::new(&self.vault_msg).color(Color32::from_rgb(245, 158, 11)));
            }
        });
        if changed {
            config::save(&self.cfg);
        }
        let _ = Act::Refresh;
    }
}
