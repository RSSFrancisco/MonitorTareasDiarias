use std::fmt;

use serde::{Deserialize, Serialize};

pub(crate) const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_IMAGE_EDGE: u32 = 3840;
pub(crate) const MAX_DESCRIPTION_CHARS: usize = 4000;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Role {
    Administrator,
    User,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Account {
    pub id: i64,
    pub username: String,
    pub role: Role,
}

impl Account {
    pub fn isAdministrator(&self) -> bool {
        self.role == Role::Administrator
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Session {
    pub account: Account,
    pub token: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ReportSummary {
    pub id: i64,
    pub username: String,
    pub date: String,
    pub capture_count: i64,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct CaptureInfo {
    pub id: i64,
    pub captured_at: i64,
    pub monitor: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ReportEdit {
    pub username: String,
    pub edited_at: i64,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Report {
    pub summary: ReportSummary,
    pub description: String,
    pub revision: i64,
    pub last_edit: Option<ReportEdit>,
    pub captures: Vec<CaptureInfo>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Jpeg(#[serde(with = "serde_bytes")] pub Vec<u8>);

#[derive(Deserialize, Serialize)]
pub(crate) struct Request {
    pub token: Option<String>,
    pub action: Action,
}

#[derive(Deserialize, Serialize)]
pub(crate) enum Action {
    Login { username: String, password: String },
    Logout,
    CreateUser { username: String, password: String },
    ListReports { date: String },
    OpenReport { report_id: i64 },
    GetImage { capture_id: i64 },
    SaveCapture { monitor: String, image: Jpeg },
    UpdateReportDescription { report_id: i64, revision: i64, description: String },
}

#[derive(Deserialize, Serialize)]
pub(crate) enum Reply {
    SignedIn(Session),
    Saved,
    Reports(Vec<ReportSummary>),
    Report(Report),
    Image(Jpeg),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum ErrorKind {
    InvalidInput,
    Unauthorized,
    Forbidden,
    NotFound,
    Conflict,
    Unavailable,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ServiceError {
    pub kind: ErrorKind,
    pub message: String,
}

impl ServiceError {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    pub(crate) fn invalidInput(message: &str) -> Self {
        Self::new(ErrorKind::InvalidInput, message)
    }

    pub(crate) fn unauthorized() -> Self {
        Self::new(ErrorKind::Unauthorized, "La sesión terminó. Inicia sesión de nuevo.")
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ServiceError {}

pub(crate) type Response = Result<Reply, ServiceError>;
