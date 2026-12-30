pub mod accounts;
pub mod contracts;
mod values;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProfileError {
    #[error("Perfil não encontrado.")]
    NotFound,
}
