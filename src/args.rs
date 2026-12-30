//! Argument tokens are never passed to a shell. Only long flags have special meaning,
//! so signed velocities, gains and pans are positional values.
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug)]
pub struct Args<'a> {
    pos: Vec<&'a str>,
    flags: BTreeMap<&'a str, Vec<&'a str>>,
}

impl<'a> Args<'a> {
    pub fn parse(args: &'a [String], switches: &[&str]) -> Result<Self> {
        let mut out = Self {
            pos: vec![],
            flags: BTreeMap::new(),
        };
        let mut it = args.iter().map(String::as_str);
        while let Some(arg) = it.next() {
            if arg == "--" {
                out.pos.extend(it);
                break;
            }
            if !arg.starts_with("--") {
                out.pos.push(arg);
                continue;
            }
            let (flag, inline) = arg
                .split_once('=')
                .map_or((arg, None), |(k, v)| (k, Some(v)));
            let value = if switches.contains(&flag) {
                ensure!(inline.is_none(), "{flag} takes no value");
                ""
            } else if let Some(value) = inline {
                value
            } else {
                it.next()
                    .filter(|s| !s.starts_with("--"))
                    .with_context(|| format!("missing value for {flag}"))?
            };
            out.flags.entry(flag).or_default().push(value);
        }
        Ok(out)
    }
    pub fn get(&self, flag: &str) -> Option<&'a str> {
        self.flags.get(flag)?.last().copied()
    }
    pub fn has(&self, flag: &str) -> bool {
        self.flags.contains_key(flag)
    }
    pub fn all(&self, flag: &str) -> Vec<&'a str> {
        self.flags.get(flag).cloned().unwrap_or_default()
    }
    pub fn pos(&self, i: usize) -> Result<&'a str> {
        self.optional(i)
            .with_context(|| format!("missing argument {}", i + 1))
    }
    pub fn optional(&self, i: usize) -> Option<&'a str> {
        self.pos.get(i).copied()
    }
    pub fn check(&self, max: usize, allowed: &[&str]) -> Result<()> {
        if let Some(extra) = self.optional(max) {
            anyhow::bail!("unexpected argument '{extra}'")
        }
        for key in self.flags.keys() {
            ensure!(allowed.contains(key), "unknown option {key}")
        }
        Ok(())
    }
}

#[derive(Default, Debug)]
pub struct Request {
    pub args: Vec<String>,
    pub home: Option<PathBuf>,
    pub rev: Option<u64>,
    pub epoch: Option<u64>,
    pub id: Option<String>,
    pub json: bool,
}

impl Request {
    pub fn parse(argv: Vec<String>) -> Result<Self> {
        let mut r = Self::default();
        let mut args = argv.into_iter();
        while let Some(word) = args.next() {
            if word == "--" {
                r.args.push(word);
                r.args.extend(args);
                break;
            }
            let (key, inline) = word
                .split_once('=')
                .map_or((word.as_str(), None), |(k, v)| (k, Some(v)));
            let mut value = || {
                inline
                    .map(String::from)
                    .or_else(|| args.next())
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .with_context(|| format!("missing value for {key}"))
            };
            match key {
                "--rev" => {
                    ensure!(r.rev.is_none(), "duplicate --rev");
                    r.rev = Some(value()?.parse().context("bad revision")?)
                }
                "--epoch" => {
                    ensure!(r.epoch.is_none(), "duplicate --epoch");
                    r.epoch = Some(value()?.parse().context("bad epoch")?)
                }
                "--request-id" => {
                    ensure!(r.id.is_none(), "duplicate --request-id");
                    let id = value()?;
                    ensure!(id.len() <= 256, "request id too long");
                    r.id = Some(id)
                }
                "--home" => {
                    ensure!(r.home.is_none(), "duplicate --home");
                    r.home = Some(value()?.into())
                }
                "--json" if inline.is_none() => r.json = true,
                _ => r.args.push(word),
            }
        }
        Ok(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn negative_values_and_repetition() {
        let argv = [
            "--json",
            "mix",
            "pan",
            "@t1",
            "-0.25",
            "--rev",
            "4",
            "--point=0,-12",
            "--point",
            "2,-10",
            "--foo",
        ];
        let req = Request::parse(argv.map(String::from).to_vec()).unwrap();
        assert_eq!(req.rev, Some(4));
        let args = Args::parse(&req.args[2..], &["--foo"]).unwrap();
        args.check(2, &["--foo", "--point"]).unwrap();
        assert_eq!(args.pos(1).unwrap(), "-0.25");
        assert_eq!(args.all("--point"), ["0,-12", "2,-10"]);
        assert!(args.check(1, &["--foo", "--point"]).is_err());
    }
}
