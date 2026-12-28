use console::Term;
use eyre::{Error, Result, bail};
use owo_colors::OwoColorize;
use std::str::FromStr;

const MAX_ATTEMPTS: u32 = 3;

pub const TABLE_STYLE: &str = "┃┃━━┣━┿┫│─┼┠┨┯┷┏┓┗┛";

pub fn yn_prompt(msg: &str) -> Result<bool> {
    eprintln!("{msg} [Y/n]");
    let term = Term::stderr();
    let mut attempt = 1;
    loop {
        let answer = term.read_char()?;
        match answer {
            'y' | 'Y' | '\n' => break Ok(true),
            'n' | 'N' => break Ok(false),
            unknown => eprintln!(
                "{} {}, press {} to confirm or {} to cancel",
                "Unknown option:".yellow().bold(),
                format!("'{unknown}'").red(),
                "'y'".green(),
                "'n'".green()
            ),
        }
        attempt += 1;
        if attempt > MAX_ATTEMPTS {
            bail!("Unable to parse response in {MAX_ATTEMPTS} attempts");
        }
    }
}

pub fn prompt_opt<T>(msg: &str) -> Result<Option<T>>
where
    T: FromStr,
    T::Err: Into<Error>,
{
    eprintln!("{msg} (leave empty for none):");
    let mut rl = rustyline::DefaultEditor::new()?;
    let buffer = rl.readline("")?;
    let str = buffer.trim();
    if str.is_empty() {
        Ok(None)
    } else {
        str.parse().map(Some).map_err(Into::into)
    }
}

pub fn prompt<T>(msg: &str) -> Result<T>
where
    T: FromStr,
    T::Err: Into<Error>,
{
    let mut attempt = 1;
    loop {
        eprintln!("{msg}:");
        let mut rl = rustyline::DefaultEditor::new()?;
        let buffer = rl.readline("")?;
        let str = buffer.trim();
        if str.is_empty() {
            eprintln!(
                "{} This field can't be empty and must be initialized",
                "Note:".cyan()
            );
        } else {
            match str.parse().map_err(Into::into) {
                Ok(v) => break Ok(v),
                Err(e) => eprintln!("{} Unable to parse: {e}", "Error:".red().bold()),
            }
        }
        attempt += 1;
        if attempt > 3 {
            bail!("Unable to parse response in {MAX_ATTEMPTS} attempts");
        }
        eprintln!("{} Attempt {attempt}/{MAX_ATTEMPTS}", "Info:".cyan())
    }
}

/// Rows without a header, fields quoted only when needed
pub fn to_csv<R, F>(rows: impl IntoIterator<Item = R>, delimiter: u8) -> Result<String>
where
    R: IntoIterator<Item = F>,
    F: AsRef<[u8]>,
{
    let mut writer = csv::WriterBuilder::new()
        .delimiter(delimiter)
        .terminator(csv::Terminator::Any(b'\n'))
        .from_writer(Vec::new());
    rows.into_iter()
        .try_for_each(|row| writer.write_record(row))?;
    Ok(String::from_utf8(writer.into_inner()?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_layout() {
        assert_eq!(to_csv([["a", "b"], ["c", ""]], b';').unwrap(), "a;b\nc;\n");
        assert_eq!(to_csv(Vec::<[&str; 2]>::new(), b';').unwrap(), "");
    }

    #[test]
    fn csv_quoting_triggers() {
        let data = [
            ("a;b", b';', "\"a;b\"\n"),
            ("a;b", b',', "a;b\n"),
            ("7,5", b',', "\"7,5\"\n"),
            ("7,5", b';', "7,5\n"),
            ("say \"hi\"", b';', "\"say \"\"hi\"\"\"\n"),
            ("two\nlines", b';', "\"two\nlines\"\n"),
            ("two\rlines", b';', "\"two\rlines\"\n"),
        ];
        for (field, delimiter, expected) in data {
            assert_eq!(to_csv([[field]], delimiter).unwrap(), expected);
        }
    }
}
