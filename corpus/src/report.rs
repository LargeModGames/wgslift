//! Markdown tables.

pub struct Table {
    rows: Vec<Vec<String>>,
}

impl Table {
    pub fn new(head: &[&str]) -> Table {
        Table {
            rows: vec![head.iter().map(|h| h.to_string()).collect()],
        }
    }

    pub fn row(&mut self, cells: impl IntoIterator<Item = String>) {
        self.rows
            .push(cells.into_iter().map(|c| c.replace('|', "\\|")).collect());
    }

    /// Prints the table. A column of numbers is on the right.
    pub fn print(&self) {
        let widths: Vec<usize> = (0..self.rows[0].len())
            .map(|c| {
                self.rows
                    .iter()
                    .map(|r| r[c].chars().count())
                    .max()
                    .unwrap_or(0)
                    .max(3)
            })
            .collect();
        let numeric: Vec<bool> = (0..widths.len())
            .map(|c| {
                let number = |s: &str| s.is_empty() || s == "-" || s.parse::<f64>().is_ok();
                self.rows.len() > 1 && self.rows[1..].iter().all(|r| number(&r[c]))
            })
            .collect();
        for (i, row) in self.rows.iter().enumerate() {
            let cells: Vec<String> = row
                .iter()
                .enumerate()
                .map(|(c, text)| match numeric[c] {
                    true => format!("{text:>width$}", width = widths[c]),
                    false => format!("{text:<width$}", width = widths[c]),
                })
                .collect();
            println!("| {} |", cells.join(" | "));
            if i == 0 {
                let rule: Vec<String> = widths
                    .iter()
                    .zip(&numeric)
                    .map(|(w, n)| format!("{}{}", "-".repeat(w - 1), if *n { ":" } else { "-" }))
                    .collect();
                println!("| {} |", rule.join(" | "));
            }
        }
        println!();
    }
}

/// `part` of `whole` in percent with one decimal, `-` when there is nothing.
pub fn percent(part: usize, whole: usize) -> String {
    match whole {
        0 => "-".to_string(),
        _ => format!("{:.1}", 100.0 * part as f64 / whole as f64),
    }
}
