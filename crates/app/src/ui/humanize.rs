//! Non-destructive comparison of two performances against the piano-roll source.
//! Only the display samples are view state. Playback and Apply share the model plan.
mod ensemble;

use std::collections::HashMap;

use cadenza_core::ClipId;
use cadenza_model::humanize::{Profile, Settings, Stats, can_add_expression};
use egui::{
	Align, Align2, Button, Color32, Id, Layout, Rect, RichText, Sense, Slider, Stroke, Ui, pos2,
	vec2,
};

use crate::i18n::{decimal, tr, trf};
use crate::state::{AppState, humanize::Audition};
use crate::theme;

#[derive(Default)]
pub(super) struct HumanizeUi {
	chart: Option<Chart>,
}

fn name(which: Audition) -> &'static str {
	match which {
		Audition::Original => tr("Original"),
		Audition::A => "A",
		Audition::B => "B",
	}
}

fn color(which: Audition) -> Color32 {
	match which {
		Audition::Original => theme::TEXT_DIM,
		Audition::A => theme::ACCENT_TEXT,
		Audition::B => theme::MOD,
	}
}

fn profile_name(profile: Profile) -> &'static str {
	match profile {
		Profile::Natural => tr("Natural"),
		Profile::BoomBap => tr("Boom bap"),
		Profile::Tight => tr("Tight"),
		Profile::Bass => tr("Bass"),
		Profile::Keys => tr("Keys"),
		Profile::Guitar => tr("Guitar"),
		Profile::Strings => tr("Strings"),
		Profile::Melody => tr("Melody"),
		Profile::Strumming => tr("Strumming"),
		Profile::Winds => tr("Winds"),
		Profile::Bowing => tr("Bowing"),
		Profile::PocketDrums => tr("Pocket Drums"),
		Profile::PocketKeys => tr("Pocket Keys"),
		Profile::PocketBass => tr("Pocket Bass"),
		Profile::PocketMelody => tr("Pocket Melody"),
		Profile::ClubDrums => tr("Club Drums"),
		Profile::SubBass => tr("Sub Bass"),
		Profile::Pulse => tr("Pulse"),
		Profile::Pads => tr("Pads"),
		Profile::Lead => tr("Lead"),
		Profile::Percussion => tr("Percussion"),
	}
}

pub(super) fn audition(state: &mut AppState, which: Audition) {
	if let Err(error) = state.audition_humanize(which) {
		state.notices.error(error);
	}
}

impl HumanizeUi {
	pub(super) fn captured_input(ctx: &egui::Context) -> bool {
		ctx.memory(|m| {
			m.top_modal_layer()
				.is_some_and(|layer| layer.id == Self::id())
		})
	}

	fn id() -> Id {
		Id::new("humanize-dialog")
	}

	pub(super) fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
		let Some(clip) = state.humanize_clip() else {
			self.chart = None;
			return;
		};
		let mut close = false;
		let mut apply = None;
		let modal = egui::Modal::new(Self::id())
			.frame(theme::dialog_frame().shadow(theme::FLOATING_SHADOW))
			.show(ctx, |ui| {
				let screen = ctx.content_rect();
				ui.set_width((screen.width() - 64.0).clamp(360.0, 710.0));
				ui.horizontal(|ui| {
					ui.label(RichText::new(tr("Humanize")).font(theme::semibold(16.0)));
					ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
						close = theme::close_glyph(ui);
						if let Some((_, c)) = state.project().find_clip(clip) {
							let count = cadenza_model::links::link_count(state.project(), clip);
							if count > 1 {
								ui.label(RichText::new(trf(" · linked ×{copies}", &[("copies", &count)]))
									.color(theme::WARNING))
									.on_hover_text(tr("This clip shares its notes with its linked copies: editing one edits all. Make unique gives it its own notes."));
							}
							ui.add(
								egui::Label::new(RichText::new(&c.name).color(theme::TEXT_DIM))
									.truncate(),
							);
						}
					});
				});
				ui.add_space(5.0);
				ui.separator();
				ui.add_space(5.0);
				self.transport(ui, state);
				ui.add_space(6.0);
				let which = state.humanize_current();
				let editing = which != Audition::Original;
				egui::ScrollArea::vertical()
					.max_height((screen.height() - 184.0).max(100.0))
					.show(ui, |ui| {
						ui.add_enabled_ui(editing, |ui| {
							let controls = if editing { which } else { Audition::A };
							let before = state.humanize_settings(controls);
							let mut settings = before;
							options(ui, &mut settings, |profile| {
								let project = state.project();
								project.find_clip(clip).is_some_and(|(_, source)| {
									can_add_expression(project, source, profile)
								})
							});
							if editing && settings != before {
								state.set_humanize_settings(which, settings);
								audition(state, which);
							}
						});
						ensemble::show(ui, state, which);
						ui.add_space(8.0);
						let settings = state.humanize_settings(which);
						if self.chart.as_ref().is_none_or(|c| {
							(c.clip, c.which, c.settings) != (clip, which, settings)
						}) {
							match Chart::new(state, clip, which, settings) {
								Ok(chart) => self.chart = Some(chart),
								Err(error) => {
									self.chart = None;
									ui.colored_label(theme::WARNING, error);
								}
							}
						}
						if let Some(chart) = &self.chart {
							chart.draw(ui);
						}
					});
				ui.add_space(6.0);
				ui.separator();
				ui.add_space(6.0);
				ui.horizontal(|ui| {
					ui.label(
						RichText::new(if editing {
							tr("One undo step")
						} else {
							tr("Choose A or B to edit")
						})
						.color(theme::TEXT_DIM),
					);
					ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
						ui.spacing_mut().button_padding = vec2(16.0, 6.0);
						let can_apply =
							editing && (self.chart.as_ref().is_some_and(|c| c.stats.changed > 0) || state.humanize_accompaniment_changed(which));
						ui.add_enabled_ui(can_apply, |ui| {
							let label = if editing {
								trf("Apply {variant}", &[("variant", &name(which))])
							} else {
								tr("Apply").to_owned()
							};
							if theme::primary_button(ui, label).clicked() {
								apply = Some(which);
							}
						});
						close |= ui.button(tr("Cancel")).clicked();
					});
				});
			});
		if close || modal.should_close() {
			state.cancel_humanize();
		} else if let Some(which) = apply {
			state.commit_humanize(which);
		}
		if !state.humanize_open() {
			self.chart = None;
		}
	}

	fn transport(&mut self, ui: &mut Ui, state: &mut AppState) {
		ui.horizontal_wrapped(|ui| {
			let playing = state.is_playing() || state.play_intent();
			let play = ui.add(
				Button::new(
					RichText::new(if playing { tr("Stop") } else { tr("Play") })
						.font(theme::semibold(12.5))
						.color(theme::PLAYING),
				)
				.min_size(vec2(78.0, 28.0))
				.fill(theme::PLAYING_SOFT),
			);
			if (play.clicked()
				|| (!ui.ctx().egui_wants_keyboard_input()
					&& !egui::Popup::is_any_open(ui.ctx())
					&& ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space))))
				&& let Err(error) = state.play_humanize()
			{
				state.notices.error(error);
			}
			ui.add_space(8.0);
			for which in [Audition::Original, Audition::A, Audition::B] {
				let active = state.humanize_current() == which;
				let ink = color(which);
				let mut button = Button::new(
					RichText::new(name(which))
						.font(theme::semibold(13.0))
						.color(ink),
				)
				.min_size(vec2(
					if which == Audition::Original {
						92.0
					} else {
						58.0
					},
					28.0,
				))
				.selected(active);
				if active {
					button = button
						.fill(theme::mix(theme::BG_PANEL, ink, 0.15))
						.stroke(Stroke::new(1.0, ink));
				}
				if ui.add(button).clicked() && !active {
					audition(state, which);
				}
			}
			ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
				let all = state.humanize_selection().is_empty();
				if ui.selectable_label(all, tr("Whole clip")).clicked() && !all {
					state.set_humanize_selection(Default::default());
					self.chart = None;
					audition(state, state.humanize_current());
				}
				if !state.view.piano.selected.is_empty()
					&& ui.selectable_label(!all, tr("Selection")).clicked()
					&& all
				{
					state.set_humanize_selection(state.view.piano.selected.clone());
					self.chart = None;
					audition(state, state.humanize_current());
				}
			});
		});
	}
}

fn profile_picker(ui: &mut Ui, settings: &mut Settings) {
	// Two columns keep the entire list reachable at 960 × 600, with the
	// Pocket and electronic profiles together in the second column.
	let label = ui.label(
		RichText::new(tr("Profile"))
			.font(theme::semibold(12.5))
			.color(theme::TEXT),
	);
	let rows = Profile::ALL.len().div_ceil(2);
	let row_height = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
	egui::ComboBox::from_id_salt("humanize-profile")
		.width(164.0)
		.height(row_height * rows as f32)
		.selected_text(profile_name(settings.profile))
		.show_ui(ui, |ui| {
			ui.set_width(2.0 * 164.0 + ui.spacing().item_spacing.x);
			ui.columns(2, |cols| {
				for (col, profiles) in cols.iter_mut().zip(Profile::ALL.chunks(rows)) {
					for &profile in profiles {
						if col
							.selectable_label(profile == settings.profile, profile_name(profile))
							.clicked()
						{
							*settings = Settings {
								seed: settings.seed,
								..Settings::preset(profile)
							};
						}
					}
				}
			});
		})
		.response
		.labelled_by(label.id);
}

fn options(ui: &mut Ui, settings: &mut Settings, can_express: impl FnOnce(Profile) -> bool) {
	egui::Frame::new()
		.fill(theme::BG_PANEL)
		.corner_radius(theme::RADIUS_LG)
		.inner_margin(egui::Margin::same(10))
		.show(ui, |ui| {
			ui.horizontal_wrapped(|ui| {
				profile_picker(ui, settings);
				if ui.button(tr("Reset")).clicked() {
					*settings = Settings::preset(settings.profile);
				}
				ui.add_space(16.0);
				let seed = ui.label(tr("Seed"));
				ui.add(egui::DragValue::new(&mut settings.seed).speed(1.0))
					.labelled_by(seed.id);
				if ui.button(tr("Regenerate")).clicked() {
					settings.seed = settings.seed.wrapping_add(1);
				}
			});
			if settings.profile.is_pocket() {
				ui.label(
					RichText::new(tr(
						"Use the same seed across parts to share a four-bar phrase.",
					))
					.color(theme::TEXT_DIM),
				);
			}
			ui.add_space(5.0);
			ui.separator();
			ui.add_space(5.0);
			ui.spacing_mut().item_spacing.x = 16.0;
			ui.columns(2, |cols| {
				let left = &mut cols[0];
				percent(left, tr("Amount"), &mut settings.amount, 100.0);
				control(
					left,
					tr("Timing"),
					Slider::new(&mut settings.timing_ms, 0.0..=60.0)
						.suffix(" ms")
						.max_decimals(1),
				);
				control(
					left,
					tr("Velocity"),
					Slider::new(&mut settings.velocity, 0..=40),
				);
				control(
					left,
					tr("Length"),
					Slider::new(&mut settings.length_pct, 0.0..=40.0)
						.suffix(" %")
						.max_decimals(1),
				);
				left.add_space(4.0);
				percent(left, tr("Anchor"), &mut settings.anchor, 100.0)
					.on_hover_text(tr("Reduce timing changes for notes that start on the beat."));
				percent(left, tr("Preserve timing"), &mut settings.preserve, 100.0)
					.on_hover_text(tr("Reduce timing changes for notes already played off the grid."));
				let right = &mut cols[1];
				control(
					right,
					tr("Offset"),
					Slider::new(&mut settings.bias_ms, -80.0..=80.0)
						.suffix(" ms")
						.max_decimals(1),
				);
				percent(right, tr("Swing"), &mut settings.swing, 75.0)
					.on_hover_text(tr("Delay alternate sixteenth notes"));
				percent(right, tr("Accents"), &mut settings.accents, 100.0);
				control(
					right,
					tr("Strum"),
					Slider::new(&mut settings.strum_ms, -100.0..=100.0)
						.suffix(" ms")
						.max_decimals(1),
				)
				.on_hover_text(if settings.profile == Profile::PocketKeys {
					tr("Shape short rolls as one chord. Negative values reverse the spread.")
				} else {
					tr("Spread chord notes from low to high. Negative values reverse the order.")
				});
				right.add_space(4.0);
				percent(right, tr("Phrasing"), &mut settings.phrase, 100.0)
					.on_hover_text(tr("Shape velocity so a phrase builds and then relaxes."));
				if settings.profile.is_drums() {
					control(
						right,
						tr("Snare offset"),
						Slider::new(&mut settings.snare_ms, -50.0..=50.0)
							.suffix(" ms")
							.max_decimals(1),
					);
				} else {
					let enabled = can_express(settings.profile);
					let response = right.add_enabled_ui(enabled, |ui| {
						percent(ui, tr("Expression"), &mut settings.expression, 100.0)
					}).inner;
					if enabled {
						response.on_hover_text(tr("Add subtle pressure, timbre and pitch changes to held notes. Existing curves are kept."));
					} else {
						response.on_disabled_hover_text(tr("Choose a sustained profile such as Lead or Pads. Drums and arpeggiated parts do not use expression."));
					}
				}
			});
			ui.horizontal_wrapped(|ui| {
				ui.checkbox(&mut settings.group_chords, tr("Group chords"))
					.on_hover_text(tr("Move chord notes together"));
				let (label, tooltip) = match settings.profile {
					Profile::ClubDrums => (
						tr("Protect all kicks"),
						tr("Keep every GM kick at its original time, even off the beat."),
					),
					Profile::SubBass => (
						tr("Lock to beat"),
						tr("Keep notes that start on the beat at their original time."),
					),
					p if p.is_drums() => (tr("Protect downbeat"), tr("Keep the kick on the downbeat")),
					_ => return,
				};
				ui.checkbox(&mut settings.protect_downbeat, label).on_hover_text(tooltip);
			});
		});
}

fn percent(ui: &mut Ui, label: &str, value: &mut f64, max: f64) -> egui::Response {
	let mut pct = *value * 100.0;
	let response = control(
		ui,
		label,
		Slider::new(&mut pct, 0.0..=max)
			.suffix(" %")
			.max_decimals(1),
	);
	if response.changed() {
		*value = pct / 100.0;
	}
	response
}

fn control(ui: &mut Ui, label: &str, slider: Slider<'_>) -> egui::Response {
	ui.horizontal(|ui| {
		ui.spacing_mut().item_spacing.x = 6.0;
		let label_width = (ui.available_width() * 0.35).min(124.0);
		ui.spacing_mut().slider_width = (ui.available_width() - label_width - 87.0).max(55.0);
		let label = ui
			.allocate_ui_with_layout(
				vec2(label_width, 22.0),
				Layout::left_to_right(Align::Center),
				|ui| {
					ui.set_min_width(label_width);
					ui.add(egui::Label::new(label).truncate())
				},
			)
			.inner;
		ui.add(slider.trailing_fill(true)).labelled_by(label.id) | label
	})
	.inner
}

struct Sample {
	original: f32,
	velocity: f32,
	shift_ms: f32,
}

struct Chart {
	clip: ClipId,
	which: Audition,
	settings: Settings,
	stats: Stats,
	samples: Vec<Sample>,
}

impl Chart {
	fn new(
		state: &AppState,
		clip: ClipId,
		which: Audition,
		settings: Settings,
	) -> Result<Self, String> {
		let plan = state.humanize_plan(which)?;
		let source = state.project().find_clip(clip).expect("planned clip").1;
		let ids = state.humanize_selection();
		let changes: HashMap<_, _> = plan.patches.iter().map(|p| (p.id, p)).collect();
		let ms = |start| state.project().tempo.tick_to_seconds(source.start + start) * 1000.0;
		// MIDI clips store notes in onset order. Sample evenly over the whole part,
		// keeping the exact full-selection statistics regardless of chart density.
		let samples = source
			.notes()
			.iter()
			.take_while(|n| n.start < source.length)
			.filter(|n| ids.is_empty() || ids.contains(&n.id))
			.step_by(plan.stats.selected.div_ceil(64).max(1))
			.map(|n| {
				let patch = changes.get(&n.id);
				Sample {
					original: n.velocity,
					velocity: patch.and_then(|p| p.velocity).unwrap_or(n.velocity),
					shift_ms: patch
						.and_then(|p| p.start)
						.map_or(0.0, |start| (ms(start) - ms(n.start)) as f32),
				}
			})
			.collect();
		Ok(Self {
			clip,
			which,
			settings,
			stats: plan.stats,
			samples,
		})
	}

	fn draw(&self, ui: &mut Ui) {
		let ink = color(self.which);
		let stats = &self.stats;
		let (r, response) =
			ui.allocate_exact_size(vec2(ui.available_width(), 116.0), Sense::hover());
		let p = ui.painter_at(r);
		p.rect_filled(r, theme::RADIUS_LG, theme::DISPLAY_BG);
		let left = r.left() + 102.0;
		let right = r.right() - 12.0;
		let zero = r.top() + 84.0;
		let base = r.top() + 53.0;
		let limit = stats.max_shift_ms.ceil().max(1.0) as f32;
		let axis = |y, label, font, fg| {
			p.text(
				pos2(r.left() + 12.0, y),
				Align2::LEFT_CENTER,
				label,
				font,
				fg,
			);
		};
		axis(
			r.top() + 17.0,
			tr("Velocity").to_owned(),
			theme::medium(11.5),
			theme::TEXT,
		);
		axis(
			r.top() + 34.0,
			tr("Original").to_owned(),
			theme::small(),
			theme::TEXT_DIM,
		);
		axis(
			zero - 9.0,
			tr("Timing").to_owned(),
			theme::medium(11.5),
			theme::TEXT,
		);
		axis(
			zero + 9.0,
			format!("±{limit:.0} ms"),
			theme::mono(10.5),
			theme::TEXT_DIM,
		);
		for y in [base, zero] {
			p.hline(left..=right, y, Stroke::new(1.0, theme::BORDER_STRONG));
		}
		let cell = (right - left) / self.samples.len().max(1) as f32;
		let w = (cell * 0.34).min(12.0);
		let hover = response.hover_pos();
		for (i, sample) in self.samples.iter().enumerate() {
			let x = left + (i as f32 + 0.5) * cell;
			if hover.is_some_and(|pos| (pos.x - x).abs() < cell * 0.5) {
				p.vline(x, r.y_range(), Stroke::new(1.0, theme::BORDER_STRONG));
				response.clone().on_hover_text(decimal(format!(
					"{:.0} → {:.0} MIDI    {:+.1} ms",
					sample.original * 127.0,
					sample.velocity * 127.0,
					sample.shift_ms
				)));
			}
			let bar = |x, velocity, color| {
				p.rect_filled(
					Rect::from_min_max(pos2(x, base - velocity * 42.0), pos2(x + w, base)),
					1.0,
					color,
				);
			};
			bar(x - w - 0.5, sample.original, theme::TEXT_FAINT);
			bar(x + 0.5, sample.velocity, ink);
			let y = zero - sample.shift_ms / limit * 22.0;
			p.vline(x, y.min(zero)..=y.max(zero), Stroke::new(1.5, ink));
			p.circle_filled(pos2(x, y), 2.4, ink);
		}
		ui.add_space(3.0);
		ui.horizontal_wrapped(|ui| {
			ui.spacing_mut().item_spacing.x = 14.0;
			ui.label(
				RichText::new(trf(
					"{n} of {total} changed",
					&[("n", &stats.changed), ("total", &stats.selected)],
				))
				.color(ink),
			);
			if self.settings.expression > 0.0 {
				ui.label(
					RichText::new(format!(
						"{}  {}",
						tr("Notes with new expression"),
						stats.expression_changed
					))
					.color(theme::TEXT_DIM),
				);
			}
			for (label, value) in [
				(
					tr("Timing RMS"),
					decimal(format!("{:.1} ms", stats.rms_shift_ms)),
				),
				(
					tr("Velocity RMS"),
					decimal(format!("{:.1}", stats.rms_velocity)),
				),
				(tr("Constrained"), stats.constrained.to_string()),
				(tr("Lengths changed"), stats.lengths_changed.to_string()),
			] {
				ui.label(RichText::new(format!("{label}  {value}")).color(theme::TEXT_DIM));
			}
		});
	}
}

#[test]
fn all_profiles_can_be_selected_at_minimum_window_size() {
	use cadenza_core::{PPQ, Tick};
	use cadenza_model::{Clip, Document, Note, Project, Track, TrackKind};
	use egui::accesskit::Role;
	use egui_kittest::{
		Harness,
		kittest::{NodeT, Queryable},
	};

	let mut state = AppState::headless();
	let mut project = Project::new("Take");
	let mut track = Track::new("Part", TrackKind::Instrument);
	let clip = Clip::midi("Intro", Tick::ZERO, Tick(4 * PPQ)).with_notes([Note::new(
		60,
		Tick(PPQ),
		Tick(PPQ),
		0.6,
	)]);
	let id = clip.id;
	track.clips.push(clip);
	project.tracks.push(track);
	state.load_document(Document::new(project), None);
	assert!(state.open_humanize(id, Default::default()));
	state.audition_humanize(Audition::A).unwrap();
	let mut dialog = HumanizeUi::default();
	let mut h = Harness::builder()
		.with_size(vec2(960.0, 600.0))
		.build_ui_state(
			move |ui, state| {
				if theme::needs_apply(ui.ctx()) {
					theme::apply(ui.ctx());
					ui.ctx().request_discard("fonts");
					return;
				}
				dialog.show(ui.ctx(), state);
			},
			state,
		);
	h.run_steps(4);
	h.get_by_label("Regenerate").click();
	h.run_steps(3);
	let seed = h.state().humanize_settings(Audition::A).seed;
	for profile in Profile::ALL.into_iter().rev() {
		let current = h.state().humanize_settings(Audition::A).profile;
		h.get_by_value(profile_name(current)).click();
		h.run_steps(3);
		let entry = h.get_by_label(profile_name(profile));
		assert!(entry.rect().top() >= 0.0 && entry.rect().bottom() <= 600.0);
		entry.click();
		h.run_steps(3);
		assert_eq!(
			h.state().humanize_settings(Audition::A),
			Settings {
				seed,
				..Settings::preset(profile)
			},
		);
		let snare = h.query_by_role_and_label(Role::Slider, "Snare offset");
		assert_eq!(snare.is_some(), profile.is_drums());
		let expression = h.query_by_role_and_label(Role::Slider, "Expression");
		if profile.is_drums() {
			assert!(expression.is_none());
		} else {
			let project = h.state().project();
			let source = project.find_clip(id).unwrap().1;
			assert_eq!(
				!expression.unwrap().accesskit_node().is_disabled(),
				can_add_expression(project, source, profile),
			);
		}
		let protection = match profile {
			Profile::ClubDrums => "Protect all kicks",
			Profile::SubBass => "Lock to beat",
			Profile::PocketDrums | Profile::BoomBap => "Protect downbeat",
			_ => continue,
		};
		let before = h.state().humanize_settings(Audition::A).protect_downbeat;
		h.get_by_role_and_label(Role::CheckBox, protection).click();
		h.run_steps(3);
		assert_ne!(
			h.state().humanize_settings(Audition::A).protect_downbeat,
			before
		);
	}
}
