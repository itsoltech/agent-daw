//! Native, selectable Markdown tables inside the variable-width producer drawer.

use crate::state::ai::markdown::{Alignment, Table};
use crate::theme;
use egui::{
	Align, Align2, CornerRadius, Galley, Label, Rect, ScrollArea, Stroke, StrokeKind, Ui, vec2,
};
use std::sync::Arc;

const LINE: f32 = 18.;
const PAD_Y: f32 = 6.;

pub(super) fn show(ui: &mut Ui, index: usize, table: &Table) {
	let available = ui.available_width();
	let pad = if available < 320. { 7. } else { 10. };
	let mut widths = vec![44_f32; table.columns.len()];
	let mut rows = Vec::with_capacity(table.rows.len());
	for (i, row) in table.rows.iter().enumerate() {
		let mut cells = Vec::with_capacity(row.len());
		for ((spans, width), alignment) in row.iter().zip(&mut widths).zip(&table.columns) {
			let mut job = if i == 0 {
				super::styled(spans, 12.5, LINE, true, theme::TEXT_DIM)
			} else {
				super::styled(spans, 13., LINE, false, theme::TEXT)
			};
			job.halign = match alignment {
				Alignment::Center => Align::Center,
				Alignment::Right => Align::Max,
				_ => Align::Min,
			};
			let cell = ui.painter().layout_job(job);
			*width = width.max(cell.size().x.ceil() + 2. * pad);
			cells.push(cell);
		}
		rows.push(cells);
	}

	fit(&mut widths, available);
	let total: f32 = widths.iter().sum();
	let mut heights = Vec::with_capacity(rows.len());
	for row in &mut rows {
		let mut height = LINE;
		for (galley, width) in row.iter_mut().zip(&widths) {
			let wrap = *width - 2. * pad;
			if galley.size().x > wrap {
				let mut job = (*galley.job).clone();
				job.wrap.max_width = wrap;
				*galley = ui.painter().layout_job(job);
			}
			height = height.max(galley.size().y);
		}
		heights.push(height + 2. * PAD_Y);
	}
	let draw = |ui: &mut Ui| draw(ui, &rows, &widths, &heights, pad);
	if total > available + 0.5 {
		ScrollArea::horizontal()
			.id_salt(("producer-table", index))
			.min_scrolled_width(0.)
			.max_width(available)
			.auto_shrink([false, true])
			.show(ui, draw);
	} else {
		draw(ui);
	}
}

/// Spare space is shared evenly. For a tight fit, keep short measurements
/// intact and wrap the longer descriptions first. Pan only very wide tables.
fn fit(widths: &mut [f32], available: f32) {
	let total: f32 = widths.iter().sum();
	let count = widths.len() as f32;
	if total <= available {
		for width in widths {
			*width += (available - total) / count;
		}
	} else if widths.iter().map(|w| w.min(76.)).sum::<f32>() > available {
		for width in widths {
			*width = width.min(180.);
		}
	} else {
		let mut ordered: Vec<_> = widths.iter_mut().collect();
		ordered.sort_by(|a, b| a.total_cmp(b));
		let mut remaining = available;
		for (i, width) in ordered.into_iter().enumerate() {
			*width = width.min(remaining / (count - i as f32));
			remaining -= *width;
		}
	}
}

fn draw(ui: &mut Ui, rows: &[Vec<Arc<Galley>>], widths: &[f32], heights: &[f32], pad: f32) {
	let size = vec2(widths.iter().sum(), heights.iter().sum());
	let (_, rect) = ui.allocate_space(size);
	let mut top = rect.top();
	let border = Stroke::new(1., theme::BORDER);
	for (i, (row, &height)) in rows.iter().zip(heights).enumerate() {
		let band = Rect::from_min_size(egui::pos2(rect.left(), top), vec2(size.x, height));
		top += height;
		if !ui.is_rect_visible(band) {
			ui.skip_ahead_auto_ids(row.len());
			continue;
		}
		if i == 0 {
			let radius = CornerRadius {
				nw: theme::RADIUS_LG,
				ne: theme::RADIUS_LG,
				..Default::default()
			};
			ui.painter().rect_filled(band, radius, theme::BG_WIDGET);
		} else {
			ui.painter().hline(band.x_range(), band.top(), border);
		}
		let mut x = rect.left();
		for (cell, &width) in row.iter().zip(widths) {
			let slot = Rect::from_min_size(
				egui::pos2(x + pad, band.top()),
				vec2(width - 2. * pad, height),
			);
			x += width;
			if !cell.is_empty() && ui.is_rect_visible(slot) {
				let align = Align2([cell.job.halign, Align::Center]);
				let bounds = align.align_size_within_rect(cell.size(), slot);
				ui.place(bounds, Label::new(cell.clone()).selectable(true));
			} else {
				ui.skip_ahead_auto_ids(1);
			}
		}
	}
	ui.painter()
		.rect_stroke(rect, theme::RADIUS_LG, border, StrokeKind::Inside);
}
