//! `--name value` options, read in any order.

use std::{collections::HashMap, str::FromStr};

use anyhow::{Context, Result, anyhow};

#[derive(Debug)]
pub struct Args {
    command: Option<String>,
    options: HashMap<String, String>,
}

impl Args {
    pub fn from_env() -> Self {
        let mut words = std::env::args().skip(1);
        let command = words.next();
        let mut options = HashMap::new();
        while let Some(word) = words.next() {
            let name = word.trim_start_matches("--").to_owned();
            options.insert(name, words.next().unwrap_or_default());
        }
        Self { command, options }
    }

    pub fn command(&mut self) -> Option<String> {
        self.command.take()
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.options.get(name).map(String::as_str)
    }

    pub fn required<T: FromStr>(&self, name: &str) -> Result<T>
    where
        T::Err: std::fmt::Display,
    {
        let text = self
            .text(name)
            .ok_or_else(|| anyhow!("--{name} is needed"))?;
        text.parse()
            .map_err(|error| anyhow!("--{name} {text:?}: {error}"))
    }

    pub fn or<T: FromStr>(&self, name: &str, default: T) -> Result<T>
    where
        T::Err: std::fmt::Display,
    {
        match self.text(name) {
            Some(_) => self.required(name),
            None => Ok(default),
        }
    }

    pub fn list(&self, name: &str) -> Vec<String> {
        self.text(name)
            .map(|text| {
                text.split(',')
                    .filter(|part| !part.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn path(&self, name: &str) -> Result<std::path::PathBuf> {
        self.text(name)
            .map(Into::into)
            .with_context(|| format!("--{name} is needed"))
    }
}
