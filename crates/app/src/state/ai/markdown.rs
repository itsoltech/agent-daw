//! Turn a complete or streaming producer reply into native text blocks.
//! HTML and link destinations stay inert. No external content is loaded.

pub use pulldown_cmark::Alignment;
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use std::mem;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Span {
	pub text: String,
	pub bold: bool,
	pub italic: bool,
	pub code: bool,
	pub strike: bool,
}

pub type Row = Vec<Vec<Span>>;

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
	pub columns: Vec<Alignment>,
	/// First row is the header. Each cell has its own inline formatting.
	pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
	Heading(u8, Vec<Span>),
	Paragraph(Vec<Span>),
	Quote(Vec<Span>),
	Item {
		marker: String,
		level: usize,
		spans: Vec<Span>,
	},
	Code(String),
	Table(Table),
	Rule,
}

const FEATURES: Options = Options::ENABLE_TABLES
	.union(Options::ENABLE_STRIKETHROUGH)
	.union(Options::ENABLE_TASKLISTS);

/// Until the first character in a new row arrives, CommonMark treats its
/// opening pipe as a separate paragraph. Keep the streamed table in place.
pub fn visible(blocks: &[Block], streaming: bool) -> &[Block] {
	if streaming
		&& let [.., Block::Table(_), Block::Paragraph(tail)] = blocks
		&& let [span] = tail.as_slice()
		&& span.text.trim() == "|"
	{
		&blocks[..blocks.len() - 1]
	} else {
		blocks
	}
}

pub fn parse(text: &str) -> Vec<Block> {
	let mut events = Parser::new_ext(text, FEATURES).into_offset_iter();
	let mut blocks = Vec::new();
	let mut line = Inline::default();
	let mut lists = Vec::new();
	let mut marker = None;
	let mut quotes = 0;
	while let Some((event, range)) = events.next() {
		match event {
			Event::Start(Tag::List(start)) => {
				// Tight lists have no paragraph events between a parent and its sublist.
				flush(&mut blocks, &mut line, &mut marker, quotes);
				lists.push(start);
			}
			Event::End(TagEnd::List(_)) => {
				lists.pop();
			}
			Event::Start(Tag::Item) => {
				let label = match lists.last_mut() {
					Some(Some(n)) => {
						let label = format!("{n}.");
						*n += 1;
						label
					}
					_ => "•".into(),
				};
				marker = Some((label, lists.len().saturating_sub(1)));
			}
			Event::TaskListMarker(done) => {
				if let Some((label, _)) = &mut marker {
					*label = if done { "✔" } else { "□" }.into();
				}
			}
			Event::Start(Tag::BlockQuote(_)) => quotes += 1,
			Event::End(TagEnd::BlockQuote(_)) => quotes -= 1,
			Event::End(TagEnd::Paragraph | TagEnd::Item) => {
				flush(&mut blocks, &mut line, &mut marker, quotes);
			}
			Event::End(TagEnd::Heading(level)) => {
				blocks.push(Block::Heading(level as u8, line.take()));
				marker = None;
			}
			Event::Start(Tag::Table(columns)) => {
				flush(&mut blocks, &mut line, &mut marker, quotes);
				blocks.push(table(columns, &text[range], &mut events));
			}
			Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock) => {
				flush(&mut blocks, &mut line, &mut marker, quotes);
				let mut code = String::new();
				for (part, _) in events.by_ref() {
					match part {
						Event::Text(s) | Event::Html(s) => code.push_str(&s),
						Event::End(TagEnd::CodeBlock | TagEnd::HtmlBlock) => break,
						_ => {}
					}
				}
				if code.ends_with('\n') {
					code.pop();
				}
				blocks.push(Block::Code(code));
			}
			Event::Rule => {
				flush(&mut blocks, &mut line, &mut marker, quotes);
				blocks.push(Block::Rule);
			}
			// Some providers use literal bullet characters in place of Markdown lists.
			Event::SoftBreak if text[range.end..].trim_start().starts_with("• ") => {
				flush(&mut blocks, &mut line, &mut marker, quotes);
			}
			Event::Text(s) if line.spans.is_empty() && s.starts_with("• ") => {
				let indent = text[..range.start].rsplit('\n').next().unwrap_or("").len();
				marker = Some(("•".into(), indent / 2));
				line.push(&s["• ".len()..], false);
			}
			other => line.event(other),
		}
	}
	blocks
}

fn flush(
	blocks: &mut Vec<Block>,
	line: &mut Inline,
	marker: &mut Option<(String, usize)>,
	quotes: usize,
) {
	let item = marker.take();
	if line.spans.is_empty() {
		return;
	}
	let spans = line.take();
	blocks.push(if let Some((marker, level)) = item {
		Block::Item {
			marker,
			level,
			spans,
		}
	} else if quotes > 0 {
		Block::Quote(spans)
	} else {
		Block::Paragraph(spans)
	});
}

fn table<'a>(
	columns: Vec<Alignment>,
	source: &str,
	events: &mut impl Iterator<Item = (Event<'a>, Range<usize>)>,
) -> Block {
	// Limit the rectangular expansion of sparse model output. Keep every line
	// available as preformatted text if a reply is too large for a widget per cell.
	if columns.len().saturating_mul(source.lines().count()) > 4096 {
		events.find(|(e, _)| matches!(e, Event::End(TagEnd::Table)));
		return Block::Code(source.trim_end().into());
	}
	let mut rows = Vec::new();
	let mut row = Row::new();
	let mut cell = Inline::default();
	for (event, _) in events {
		match event {
			Event::End(TagEnd::TableCell) => row.push(cell.take()),
			Event::End(TagEnd::TableHead | TagEnd::TableRow) => rows.push(mem::take(&mut row)),
			Event::End(TagEnd::Table) => break,
			other => cell.event(other),
		}
	}
	Block::Table(Table { columns, rows })
}

#[derive(Default)]
struct Inline {
	spans: Vec<Span>,
	bold: usize,
	italic: usize,
	strike: usize,
	destinations: Vec<String>,
}

impl Inline {
	fn take(&mut self) -> Vec<Span> {
		mem::take(&mut self.spans)
	}

	fn push(&mut self, text: &str, code: bool) {
		if text.is_empty() {
			return;
		}
		let bold = self.bold > 0;
		let italic = self.italic > 0;
		let strike = self.strike > 0;
		if let Some(last) = self.spans.last_mut()
			&& (last.bold, last.italic, last.code, last.strike) == (bold, italic, code, strike)
		{
			last.text.push_str(text);
		} else {
			self.spans.push(Span {
				text: text.into(),
				bold,
				italic,
				code,
				strike,
			});
		}
	}

	fn event(&mut self, event: Event<'_>) {
		match event {
			Event::Start(Tag::Strong) => self.bold += 1,
			Event::End(TagEnd::Strong) => self.bold -= 1,
			Event::Start(Tag::Emphasis) => self.italic += 1,
			Event::End(TagEnd::Emphasis) => self.italic -= 1,
			Event::Start(Tag::Strikethrough) => self.strike += 1,
			Event::End(TagEnd::Strikethrough) => self.strike -= 1,
			Event::Text(s) | Event::InlineHtml(s) | Event::Html(s) => self.push(&s, false),
			Event::Code(s) => self.push(&s, true),
			Event::SoftBreak => self.push(" ", false),
			Event::HardBreak => self.push("\n", false),
			Event::Start(
				Tag::Link {
					link_type,
					dest_url,
					..
				}
				| Tag::Image {
					link_type,
					dest_url,
					..
				},
			) => {
				self.destinations.push(
					if matches!(link_type, LinkType::Autolink | LinkType::Email) {
						String::new()
					} else {
						dest_url.into_string()
					},
				);
			}
			Event::End(TagEnd::Link | TagEnd::Image) => {
				if let Some(dest) = self.destinations.pop()
					&& !dest.is_empty()
				{
					self.push(&format!(" ({dest})"), false);
				}
			}
			_ => {}
		}
	}
}

pub fn inline(text: &str) -> Vec<Span> {
	let mut line = Inline::default();
	for event in Parser::new_ext(text, FEATURES) {
		line.event(event);
	}
	line.spans
}

#[cfg(test)]
mod tests {
	use super::*;

	fn plain(spans: &[Span]) -> String {
		spans.iter().map(|s| s.text.as_str()).collect()
	}

	#[test]
	fn comparison_keeps_cells_alignment_and_inline_formatting() {
		let blocks = parse(
			"Intro\n\nTrack | Pan | Level\n:---|:---:|---:\nKick \\| Snare | `C` | **−1.7 dB**\nBass | R\n\nDone.",
		);
		let [
			Block::Paragraph(_),
			Block::Table(table),
			Block::Paragraph(tail),
		] = &blocks[..]
		else {
			panic!("{blocks:?}")
		};
		assert_eq!(
			table.columns,
			[Alignment::Left, Alignment::Center, Alignment::Right]
		);
		assert_eq!(table.rows.len(), 3);
		assert_eq!(plain(&table.rows[0][0]), "Track");
		assert_eq!(plain(&table.rows[1][0]), "Kick | Snare");
		assert!(table.rows[1][1][0].code);
		assert!(table.rows[1][2][0].bold);
		assert_eq!(plain(&table.rows[1][2]), "−1.7 dB");
		assert!(table.rows[2][2].is_empty());
		assert_eq!(plain(tail), "Done.");
	}

	#[test]
	fn partial_replies_and_literal_pipes_do_not_lose_content() {
		let header = "| Peak | Value |\n|---|---:|";
		let reply = format!("{header}\n| Master | **−1.7 dBTP** |");
		for (end, _) in reply.char_indices().filter(|(i, _)| *i >= header.len()) {
			let blocks = parse(&reply[..end]);
			let [Block::Table(table)] = visible(&blocks, true) else {
				panic!("{blocks:?} at {end}")
			};
			assert!(table.rows.iter().all(|row| row.len() == 2));
			if reply[..end].ends_with('|') && blocks.len() == 2 {
				assert_eq!(visible(&blocks, false).len(), 2);
			}
		}
		let blocks = parse(&format!("L | R\n\n~~~text\n{reply}\n~~~"));
		assert!(matches!(&blocks[0], Block::Paragraph(s) if plain(s) == "L | R"));
		assert_eq!(blocks[1], Block::Code(reply));
	}

	#[test]
	fn rich_text_preserves_breaks_and_leaves_external_content_inert() {
		let blocks = parse(
			"> **Peak _after_**  \n> ~~hot~~ OK\n\n---\n\n- [x] Mix\n- [ ] Export\n\n• One\n• Two\n\n[Guide](https://example.org)\n\n<img src=\"test\">",
		);
		let Block::Quote(quote) = &blocks[0] else {
			panic!("{blocks:?}")
		};
		assert_eq!(plain(quote), "Peak after\nhot OK");
		assert!(
			quote
				.iter()
				.any(|s| s.bold && s.italic && s.text == "after")
		);
		assert!(quote.iter().any(|s| s.strike && s.text == "hot"));
		assert_eq!(blocks[1], Block::Rule);
		for (block, expected) in blocks[2..6].iter().zip(["✔", "□", "•", "•"]) {
			assert!(matches!(block, Block::Item {marker, ..} if marker == expected));
		}
		assert!(
			matches!(&blocks[6], Block::Paragraph(s) if plain(s) == "Guide (https://example.org)")
		);
		assert_eq!(blocks[7], Block::Code("<img src=\"test\">".into()));
	}

	#[test]
	fn large_sparse_table_keeps_the_source_and_the_following_paragraph() {
		let source = format!(
			"{}\n{}\n{}",
			"|col".repeat(80),
			"|---".repeat(80),
			"|x\n".repeat(80)
		);
		let blocks = parse(&format!("{source}\nAfter."));
		assert_eq!(blocks[0], Block::Code(source.trim_end().into()));
		assert!(matches!(&blocks[1], Block::Paragraph(s) if plain(s) == "After."));
	}

	#[test]
	fn blocks_and_inline_styles() {
		let blocks = parse(
			"## Done\nAdded a **bass** line on `Bass`,\nin *A minor*.\n\n- one\n  - nested\n2. two\n```\nC4 E4\n```\nend **open",
		);
		assert_eq!(blocks.len(), 7, "{blocks:?}");
		assert!(matches!(&blocks[0], Block::Heading(2, s) if plain(s) == "Done"));
		let Block::Paragraph(p) = &blocks[1] else {
			panic!()
		};
		assert_eq!(plain(p), "Added a bass line on Bass, in A minor.");
		assert!(p.iter().any(|s| s.bold && s.text == "bass"));
		assert!(p.iter().any(|s| s.code && s.text == "Bass"));
		assert!(p.iter().any(|s| s.italic && s.text == "A minor"));
		assert!(matches!(&blocks[2], Block::Item { marker, level: 0, .. } if marker == "•"));
		assert!(matches!(&blocks[3], Block::Item { level: 1, .. }));
		assert!(matches!(&blocks[4], Block::Item { marker, .. } if marker == "2."));
		assert_eq!(blocks[5], Block::Code("C4 E4".into()));
		// The unclosed marker stays text (in the trailing paragraph).
		let last = parse("end **open");
		assert!(matches!(&last[0], Block::Paragraph(s) if plain(s) == "end **open"));
		// A list marker without a space is text, as is "3 * 4".
		assert!(matches!(&parse("3 * 4")[0], Block::Paragraph(s) if plain(s) == "3 * 4"));
	}
}
