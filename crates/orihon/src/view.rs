use crate::{Entry, Key, Span, branch_source};
use anyhow::{Context, Result, bail};
use hearth::machines::{
    Transition,
    orihon::{OrihonViewEvent as Event, OrihonViewMode as Mode, step_view},
};
use std::collections::HashMap;

/// Supply a single book's leaves in order and built parents after their children.
pub struct View {
    id: String,
    mode: Mode,
    nodes: HashMap<Span, Entry>,
    lines: Vec<Span>,
    end: u64,
}

impl View {
    pub fn new(id: String) -> Self {
        Self {
            id,
            mode: Mode::Growing,
            nodes: HashMap::new(),
            lines: Vec::new(),
            end: 0,
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn add(&mut self, entry: Entry) -> Result<()> {
        let Key::Node(span) = entry.key() else {
            bail!("expected a view node")
        };

        if self.nodes.contains_key(&span) {
            bail!("duplicate view node");
        }

        if let Some([left, right]) = span.children() {
            let source = branch_source(
                self.nodes.get(&left).context("missing left child")?,
                self.nodes.get(&right).context("missing right child")?,
            );

            if entry.source.as_ref() != Some(&source) {
                bail!("stale view parent");
            }
        } else {
            if span.first() != self.end {
                bail!("out-of-order leaf");
            }
            self.lines.push(span);
            self.end += 1;
        }
        self.nodes.insert(span, entry);
        Ok(())
    }

    /// Expand only the fold crossing the exclusive cursor.
    pub fn cut(&self, end: u64) -> Result<Vec<Span>> {
        if end > self.end {
            bail!("cut beyond view");
        }
        let whole = self.lines.partition_point(|span| span.last() < end);
        let mut result = self.lines[..whole].to_vec();
        let mut covered = result.last().map_or(0, |span| span.last() + 1);
        let mut rest = self.lines.get(whole).copied();

        while covered < end {
            let span = rest.context("missing fold")?;
            let [left, right] = span.children().context("invalid fold boundary")?;

            if end < right.first() {
                rest = Some(left);
            } else {
                result.push(left);
                covered = right.first();
                rest = Some(right);
            }
        }
        Ok(result)
    }

    pub fn render(&self, end: u64) -> Result<String> {
        Ok(self
            .cut(end)?
            .iter()
            .flat_map(|span| [self.nodes[span].text(), "\n"])
            .collect())
    }

    /// Stay compacting if no built parent can bring the view down to target.
    pub fn merge_down(&mut self, budget: usize, target: usize) -> Result<Vec<Transition>> {
        if target > budget {
            bail!("compaction target exceeds budget");
        }
        let mut bytes: usize = self
            .lines
            .iter()
            .map(|s| self.nodes[s].text.len() + 1)
            .sum();
        let mut changes = Vec::new();

        if self.mode == Mode::Growing {
            if bytes <= budget {
                return Ok(changes);
            }
            changes.push(self.step(Event::ExceedBudget)?);
        }
        while bytes > target {
            let Some((i, parent)) = self.next_merge() else {
                return Ok(changes);
            };
            let removed: usize = self
                .lines
                .splice(i..i + 2, [parent])
                .map(|s| self.nodes[&s].text.len() + 1)
                .sum();
            bytes -= removed;
            bytes += self.nodes[&parent].text.len() + 1;
        }
        changes.push(self.step(Event::FitWithinBudget)?);
        Ok(changes)
    }

    fn step(&mut self, event: Event) -> Result<Transition> {
        let (mode, change) = step_view(&self.id, self.mode, event)?;
        self.mode = mode;
        Ok(change)
    }

    fn next_merge(&self) -> Option<(usize, Span)> {
        // A built parent implies both children were admitted by add(). The
        // contiguous frontier lets us look up the parent from the first child.
        self.lines
            .windows(2)
            .enumerate()
            .filter_map(|(i, pair)| {
                let parent = pair[0].parent()?;
                self.nodes.get(&parent)?;
                if parent.children()? != [pair[0], pair[1]] {
                    return None;
                }

                Some((i, parent))
            })
            .min_by(|(_, a), (_, b)| {
                b.compare_age(*a, self.end)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    }
}
