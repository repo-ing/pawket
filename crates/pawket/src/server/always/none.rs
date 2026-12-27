//! Systems where Pawket doesn't open by itself.

use std::{io, path::Path};

pub enum Starter {}
pub enum Awake {}

impl Starter {
    pub fn find(_: u16, _: &Path) -> Option<Self> {
        None
    }
    pub fn is_on(&self) -> bool {
        match *self {}
    }
    pub fn problem(&self) -> Option<&'static str> {
        match *self {}
    }
    pub fn set(&self, _: bool) -> io::Result<()> {
        match *self {}
    }
}

impl Awake {
    pub fn hold() -> Option<Self> {
        None
    }
    pub fn lasts(&mut self) -> bool {
        match *self {}
    }
}
