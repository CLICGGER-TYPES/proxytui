pub mod config;
pub mod error;
pub mod link;
pub mod model;
pub mod presets;
pub mod settings;
pub mod sub;
pub mod util;

pub use error::{Error, Result};
pub use model::*;

/// 解析结果：一个输入可能包含多条链接
pub use link::parse_link;
