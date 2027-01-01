//! What must hold for the rows of a reply without a layout.

use super::laid_out::{PLAIN, read_colors, read_marks};
use super::*;

impl Round {
    /// The rows of the lines that `view` asked for last.
    pub(super) fn check_rows(&self, reply: &Reply) -> Result<(), String> {
        let open = &self.session.documents[&EDITED[self.own]];
        let mut fields = Fields(&reply.fields);
        (0..2).try_for_each(|_| fields.number().map(drop))?;
        fields.byte()?;
        for _ in 0..fields.number()? {
            (0..2).try_for_each(|_| fields.number().map(drop))?;
        }
        (0..2).try_for_each(|_| fields.number().map(drop))?;
        let columns = self.check_part(&mut fields, open.first, open.count, open.columns)?;
        if open.columns.are_told || !open.doc.marks().is_empty() {
            read_marks(&mut fields)?;
        }
        check_end(fields, open.columns, columns)
    }

    /// The same for those of a request to read, which has all of its fields.
    pub(super) fn check_read(&self, asked: &[u8], reply: &Reply) -> Result<(), String> {
        let (mut asked, mut fields) = (Fields(asked), Fields(&reply.fields));
        (0..2).try_for_each(|_| fields.number().map(drop))?;
        let parts = (0..asked.number()?).map(|_| Ok((asked.number()?, asked.number()?)));
        let parts = parts.collect::<Result<Vec<_>, String>>()?;
        let (wanted, mut columns) = (Columns::read(&mut asked)?, Vec::new());
        for (first, count) in parts {
            columns.extend(self.check_part(&mut fields, first, count, wanted)?);
            read_marks(&mut fields)?;
        }
        check_end(fields, wanted, columns)
    }

    /// Holds rows to the text and the colors of whole lines, and gives where each starts in its line and how long that is.
    fn check_part(
        &self,
        fields: &mut Fields,
        first: usize,
        count: usize,
        columns: Columns,
    ) -> Result<Vec<(usize, usize)>, String> {
        let open = &self.session.documents[&EDITED[self.own]];
        let text = open.doc.text();
        let first = first.min(text.line_count() - 1);
        let last = (first + count).min(text.line_count());
        if (fields.number()?, fields.number()?) != (first, last - first) {
            return Err("a reply holds other rows than it was asked for".to_owned());
        }
        let (mut told, mut tokens) = (Vec::new(), Vec::new());
        for number in first..last {
            let line = text.line(number);
            let from = floor_char_boundary(&line, columns.first);
            let to = floor_char_boundary(&line, columns.first.saturating_add(columns.count));
            let (at, row, bits) = (fields.number()?, fields.text()?.to_owned(), fields.byte()?);
            if (at, row.as_str(), bits & 2 != 0) != (text.line_start(number) + from, &line[from..to], to < line.len()) {
                return Err(format!("line {number} from {from} to {to} is {row:?} at {at}, {bits}"));
            }
            let kinds = read_colors(fields, &row)?;
            if bits & 1 != 0 && open.highlighter.is_known(number) {
                open.highlighter.colors(number, &line, &mut tokens);
                let mut wanted = vec![PLAIN; line.len()];
                tokens.iter().for_each(|t| wanted[t.start as usize..t.end as usize].fill(token_number(t.kind)));
                if kinds != wanted[from..to] {
                    return Err(format!("line {number} from {from} to {to} has the wrong colors"));
                }
            }
            told.push((from, line.len()));
        }
        Ok(told)
    }
}

/// Behind all rows of a host that asked for a part of each stands which one it is.
fn check_end(mut fields: Fields, columns: Columns, wanted: Vec<(usize, usize)>) -> Result<(), String> {
    if columns.are_told {
        let told = (0..fields.number()?).map(|_| Ok((fields.number()?, fields.number()?)));
        let told = told.collect::<Result<Vec<_>, String>>()?;
        if told != wanted {
            return Err(format!("the parts of lines are {told:?} and not {wanted:?}"));
        }
    }
    if fields.is_empty() { Ok(()) } else { Err("something is behind the rows".to_owned()) }
}
