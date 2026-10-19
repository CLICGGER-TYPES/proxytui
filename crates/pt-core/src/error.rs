use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("无法识别的链接: {0}")]
    InvalidLink(String),

    #[error("不支持的协议: {0}")]
    UnsupportedProtocol(String),

    #[error("缺少必填字段: {0}")]
    MissingField(&'static str),

    #[error("字段格式错误: {0}")]
    InvalidField(String),

    #[error("base64 解码失败")]
    Base64,

    #[error("JSON 解析失败: {0}")]
    Json(#[from] serde_json::Error),

    #[error("YAML 解析失败: {0}")]
    Yaml(#[from] serde_yaml::Error),

    #[error("URL 解析失败: {0}")]
    Url(#[from] url::ParseError),

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;
