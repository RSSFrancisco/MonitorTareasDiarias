use std::collections::HashMap;
use std::time::{Duration, Instant};

use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use rand_core::OsRng;
use uuid::Uuid;

use crate::model::{Account, ErrorKind, ServiceError, Session};

const SESSION_LENGTH: Duration = Duration::from_secs(12 * 60 * 60);

pub(crate) fn normalizeUsername(username: &str) -> Result<String, ServiceError> {
    let name = username.trim().to_ascii_lowercase();
    if !(3..=48).contains(&name.len())
        || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        return Err(ServiceError::invalidInput(
            "Usa de 3 a 48 letras sin acentos, números, puntos, guiones o guiones bajos para el usuario.",
        ));
    }
    Ok(name)
}

pub(crate) fn validatePassword(password: &str) -> Result<(), ServiceError> {
    if password.chars().count() < 12 || password.len() > 256 {
        return Err(ServiceError::invalidInput(
            "La contraseña debe tener al menos 12 caracteres y ocupar hasta 256 bytes.",
        ));
    }
    Ok(())
}

pub(crate) fn hashPassword(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default().hash_password(password.as_bytes(), &salt)?;
    Ok(hash.to_string())
}

pub(crate) fn verifyPassword(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash)
        .is_ok_and(|parsed| Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
}

#[derive(Default)]
pub(crate) struct Sessions {
    entries: HashMap<String, (Instant, Account)>,
}

impl Sessions {
    pub(crate) fn startSession(&mut self, account: Account) -> Result<Session, ServiceError> {
        let now = Instant::now();
        self.entries.retain(|_, (expiration, _)| *expiration > now);
        if self.entries.len() >= 128 {
            return Err(ServiceError::new(ErrorKind::Unavailable, "Hay demasiadas sesiones abiertas."));
        }
        let token = Uuid::new_v4().to_string();
        self.entries.insert(token.clone(), (now + SESSION_LENGTH, account.clone()));
        Ok(Session { account, token })
    }

    pub(crate) fn getAccount(&self, token: &str) -> Result<Account, ServiceError> {
        self.entries.get(token)
            .filter(|(expiration, _)| *expiration > Instant::now())
            .map(|(_, account)| account.clone())
            .ok_or_else(ServiceError::unauthorized)
    }

    pub(crate) fn endSession(&mut self, token: &str) {
        self.entries.remove(token);
    }
}
