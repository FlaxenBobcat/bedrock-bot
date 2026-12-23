pub(crate) mod https;
pub mod identity;
pub mod link;
pub mod login;
pub mod microsoft;

/// Handshakes go over plain HTTP, so anyone on the way can read them. Within this computer nobody is.
pub fn is_this_pc(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

pub type Failure = Box<dyn std::error::Error + Send + Sync>;
