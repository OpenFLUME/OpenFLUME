use super::Ctx;
use crate::error::{Error, Result};

pub fn generate(_ctx: &Ctx) -> Result<()> {
    Err(Error::Invalid("report generator not yet ported".into()))
}
