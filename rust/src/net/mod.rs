pub mod identity;
pub mod link;
pub mod login;

pub type Failure = Box<dyn std::error::Error + Send + Sync>;
