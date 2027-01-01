//! Layout shared by operation-specific reports in the producer panel.
use super::{Call, Card, Note, readable};
use crate::{i18n::tr, theme};
use egui::cache::FrameCache;
use egui::{FontId, Frame, Margin, Rect, RichText, Stroke, Ui, pos2, vec2};
use std::sync::Arc;

pub(super) fn show(ui: &mut Ui, card: &Card, call: Call<'_>) {
	Frame::new()
		.fill(theme::BG_RAISED)
		.corner_radius(theme::RADIUS_LG)
		.inner_margin(Margin::symmetric(12, 8))
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			ui.spacing_mut().item_spacing = vec2(8., 6.);
			if !card.stats.is_empty() {
				stats(ui, &card.stats);
			}
			if !card.roll.is_empty() {
				roll(ui, &card.roll);
			}
			if card.line.len() >= 2 {
				curve(ui, &card.line);
				if matches!(
					call.name,
					"analyze_mix" | "analyze_track" | "compare_to_reference" | "match_eq"
				) {
					frequencies(ui, call.name, &card.line);
				}
			}
			if !card.tags.is_empty() {
				ui.horizontal_wrapped(|ui| {
					ui.spacing_mut().item_spacing = vec2(12., 4.);
					for tag in &card.tags {
						ui.add(
							egui::Label::new(
								RichText::new(tag)
									.font(theme::medium(12.))
									.color(theme::TEXT),
							)
							.wrap(),
						);
					}
				});
			}
			if !card.fields.is_empty() {
				fields(ui, &card.fields, Vec::as_slice);
			}
			if call.ok == Some(false) {
				let message = readable(call.summary).unwrap_or_else(|| tr("Failed").into());
				ui.label(
					RichText::new(message)
						.size(12.)
						.color(theme::ERROR)
						.line_height(Some(17.)),
				);
			}
			disclosures(ui, call, card.knowledge_body.as_deref());
		});
}

/// Spectra and EQ responses use ISO bands in logarithmic order. Keep the
/// axis readable even in the 360-point drawer.
fn frequencies(ui: &mut Ui, name: &str, line: &[(f32, f32)]) {
	use cadenza_analysis::spectrum::{OCTAVE_HZ, THIRD_OCTAVE_HZ};
	let hz: &[f32] = if matches!(name, "analyze_mix" | "compare_to_reference") {
		&OCTAVE_HZ
	} else {
		&THIRD_OCTAVE_HZ
	};
	let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.), egui::Sense::hover());
	let label = |p, anchor, text| {
		ui.painter()
			.text(p, anchor, text, theme::small(), theme::TEXT_DIM)
	};
	let first = hz[line[0].0 as usize];
	let last = hz[line[line.len() - 1].0 as usize];
	label(
		rect.left_center(),
		egui::Align2::LEFT_CENTER,
		format!("{} Hz", super::num(first.into())),
	);
	let unit = if name == "compare_to_reference" {
		"Δ dB"
	} else {
		"dB"
	};
	let lo = line.iter().map(|&(_, y)| y).fold(f32::INFINITY, f32::min);
	let hi = line
		.iter()
		.map(|&(_, y)| y)
		.fold(f32::NEG_INFINITY, f32::max);
	label(
		rect.center(),
		egui::Align2::CENTER_CENTER,
		crate::i18n::decimal(format!("{lo:.1} … {hi:.1} {unit}")),
	);
	label(
		rect.right_center(),
		egui::Align2::RIGHT_CENTER,
		format!("{} kHz", super::num(f64::from(last) / 1000.)),
	);
}

fn fields<T>(ui: &mut Ui, rows: &[(String, T)], parts: impl Fn(&T) -> &[String]) {
	let width = ui.available_width();
	let label_width = rows
		.iter()
		.map(|(k, _)| {
			ui.painter()
				.layout_no_wrap(k.clone(), FontId::proportional(12.), theme::TEXT_DIM)
				.size()
				.x
		})
		.fold(0., f32::max)
		.clamp(width * 0.32, width * 0.44);
	for (label, value) in rows {
		ui.horizontal_top(|ui| {
			ui.spacing_mut().item_spacing.x = 12.;
			ui.vertical(|ui| {
				ui.set_width(label_width);
				ui.add(
					egui::Label::new(
						RichText::new(label)
							.size(12.)
							.line_height(Some(17.))
							.color(theme::TEXT_DIM),
					)
					.wrap(),
				);
			});
			ui.spacing_mut().interact_size.y = 17.;
			ui.horizontal_wrapped(|ui| {
				ui.spacing_mut().item_spacing = vec2(12., 4.);
				for part in parts(value) {
					ui.add(
						egui::Label::new(
							RichText::new(part)
								.font(theme::medium(12.5))
								.line_height(Some(17.))
								.color(theme::TEXT),
						)
						.wrap(),
					);
				}
			});
		});
	}
}

fn stats(ui: &mut Ui, rows: &[(String, String)]) {
	let width = ui.available_width() / rows.len() as f32 - 8.;
	if rows.iter().any(|(label, value)| {
		ui.painter()
			.layout_no_wrap(value.clone(), theme::semibold(15.), theme::TEXT)
			.size()
			.x > width
			|| ui
				.painter()
				.layout_no_wrap(label.clone(), theme::small(), theme::TEXT_DIM)
				.size()
				.x > width
	}) {
		fields(ui, rows, std::slice::from_ref);
		return;
	}
	ui.columns(rows.len(), |cols| {
		for (col, (label, value)) in cols.iter_mut().zip(rows) {
			col.spacing_mut().item_spacing.y = 2.;
			col.label(
				RichText::new(label)
					.font(theme::small())
					.color(theme::TEXT_DIM),
			);
			col.label(
				RichText::new(value)
					.font(theme::semibold(15.))
					.color(theme::TEXT),
			);
		}
	});
	ui.add_space(2.);
}

fn disclosures(ui: &mut Ui, call: Call<'_>, body: Option<&str>) {
	let caption = |label: &str| {
		egui::text::LayoutJob::simple_singleline(label.to_owned(), theme::small(), theme::TEXT_DIM)
	};
	if let Some(body) = body {
		let title = caption(tr("Full entry"));
		super::super::disclosure_row(ui, "knowledge-entry", title, None, |ui, _| {
			egui::ScrollArea::vertical()
				.id_salt("entry")
				.max_height(240.)
				.show(ui, |ui| super::super::markdown_ui(ui, body, false));
		});
	}
	let title = caption(tr("Technical details"));
	super::super::disclosure_row(ui, "tool-technical", title, None, |ui, _| {
		ui.set_width(ui.available_width());
		ui.label(
			RichText::new(call.name)
				.font(theme::mono(11.5))
				.color(theme::TEXT),
		);
		egui::ScrollArea::vertical()
			.id_salt("payload")
			.max_height(240.)
			.show(ui, |ui| {
				for (label, text) in [
					(tr("Arguments"), call.args),
					(tr("Result"), call.result.unwrap_or(call.summary)),
				] {
					if text.is_empty() || text == "{}" {
						continue;
					}
					ui.label(
						RichText::new(label)
							.font(theme::small())
							.color(theme::TEXT_DIM),
					);
					let pretty = ui.memory_mut(|mem| {
						mem.caches
							.cache::<FrameCache<Arc<str>, super::super::ChatDisplay>>()
							.get(text)
							.clone()
					});
					super::super::code_block(ui, &pretty);
				}
			});
	});
}

fn graph(ui: &mut Ui) -> Rect {
	let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 74.), egui::Sense::hover());
	let plot = rect.shrink(4.);
	for t in [0., 0.5, 1.] {
		ui.painter().hline(
			plot.x_range(),
			egui::lerp(plot.y_range(), t),
			Stroke::new(1., theme::BORDER_STRONG),
		);
	}
	plot
}

fn roll(ui: &mut Ui, notes: &[Note]) {
	let p = graph(ui);
	let end = notes.iter().map(|n| n.end).fold(0., f32::max);
	let low = notes.iter().map(|n| n.pitch).min().unwrap_or_default();
	let high = notes.iter().map(|n| n.pitch).max().unwrap_or_default();
	let step = (p.height() / f32::from(high - low + 1)).min(8.);
	for n in notes {
		let x = egui::lerp(p.x_range(), n.start / end);
		let y = p.center().y + (f32::from(high - n.pitch) - f32::from(high - low) / 2.) * step;
		let right = egui::lerp(p.x_range(), n.end / end);
		let size = vec2((right - x - 1.).max(1.5), (step - 0.8).max(2.));
		let rect = Rect::from_min_size(pos2(x, y - size.y / 2.), size);
		ui.painter().rect_filled(
			rect,
			0.,
			theme::ACCENT.lerp_to_gamma(theme::ACCENT_TEXT, n.velocity),
		);
	}
}

fn curve(ui: &mut Ui, points: &[(f32, f32)]) {
	let p = graph(ui);
	let axis = |f: fn(&(f32, f32)) -> f32| {
		let lo = points.iter().map(f).fold(f32::INFINITY, f32::min);
		let hi = points.iter().map(f).fold(f32::NEG_INFINITY, f32::max);
		move |x: f32| {
			if hi > lo {
				((f64::from(x) - f64::from(lo)) / (f64::from(hi) - f64::from(lo))) as f32
			} else {
				0.5
			}
		}
	};
	let x = axis(|p| p.0);
	let y = axis(|p| p.1);
	let line = points
		.iter()
		.map(|&(t, v)| {
			pos2(
				egui::lerp(p.x_range(), x(t)),
				egui::lerp(p.y_range(), 1. - y(v)),
			)
		})
		.collect::<Vec<_>>();
	if line.len() <= 16 {
		for &point in &line {
			ui.painter().rect_filled(
				Rect::from_center_size(point, vec2(4., 4.)),
				0.,
				theme::AUTOMATION,
			);
		}
	}
	ui.painter()
		.add(egui::Shape::line(line, Stroke::new(1.6, theme::AUTOMATION)));
}
