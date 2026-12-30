use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("フォルダが選択されていません")]
    NoRoot,
    #[error("選択したフォルダの外は開けません")]
    OutsideRoot,
    #[error("フォルダが見つかりません")]
    NotFound,
    #[error("このフォルダを読み取る権限がありません")]
    PermissionDenied,
    #[error("フォルダではありません")]
    NotADirectory,
    #[error("選択したフォルダの外は開けません")]
    Forbidden,
    #[error("{0}")]
    Io(String),
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoRoot => "no_root",
            Self::OutsideRoot => "outside_root",
            Self::NotFound => "not_found",
            Self::PermissionDenied => "permission_denied",
            Self::NotADirectory => "not_a_directory",
            Self::Forbidden => "forbidden",
            Self::Io(_) => "io",
        }
    }

    pub fn from_io(err: std::io::Error) -> Self {
        match err.kind() {
            std::io::ErrorKind::NotFound => Self::NotFound,
            std::io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            _ => Self::Io(err.to_string()),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct CommandError {
    pub code: String,
    pub message: String,
}

impl From<AppError> for CommandError {
    fn from(value: AppError) -> Self {
        Self {
            code: value.code().to_string(),
            message: value.to_string(),
        }
    }
}

impl From<std::io::Error> for AppError {
    fn from(value: std::io::Error) -> Self {
        Self::from_io(value)
    }
}
