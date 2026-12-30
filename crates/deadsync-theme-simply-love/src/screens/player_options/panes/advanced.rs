mod bindings;
mod bitmask_custom;
mod rows;
#[cfg(test)]
mod tests;

pub(super) use self::rows::build_advanced_rows;
