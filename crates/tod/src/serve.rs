pub mod args;
pub mod health;
pub mod layout;
pub mod setup;
pub mod stop;

use std::sync::Arc;

use self::stop::Stop;

pub type Stops = Arc<dyn Fn(Stop<'_>) + Send + Sync>;
