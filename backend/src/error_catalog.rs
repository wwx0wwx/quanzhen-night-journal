#[derive(Debug, Clone, Copy)]
pub struct ErrorMeta {
    pub http_status: u16,
    pub code: i32,
    pub key: &'static str,
}

pub const ERRORS: &[(&str, ErrorMeta)] = &[
    (
        "validation_error",
        ErrorMeta {
            http_status: 400,
            code: 1001,
            key: "errors.codes.1001",
        },
    ),
    (
        "not_found",
        ErrorMeta {
            http_status: 404,
            code: 1002,
            key: "errors.codes.1002",
        },
    ),
    (
        "not_authenticated",
        ErrorMeta {
            http_status: 401,
            code: 2001,
            key: "errors.raw.not_authenticated",
        },
    ),
    (
        "invalid_credentials",
        ErrorMeta {
            http_status: 401,
            code: 2001,
            key: "errors.raw.invalid_credentials",
        },
    ),
    (
        "token_invalid",
        ErrorMeta {
            http_status: 401,
            code: 2001,
            key: "errors.raw.token_invalid",
        },
    ),
    (
        "user_not_found",
        ErrorMeta {
            http_status: 401,
            code: 2001,
            key: "errors.raw.user_not_found",
        },
    ),
    (
        "twofa_required",
        ErrorMeta {
            http_status: 401,
            code: 2003,
            key: "errors.raw.twofa_required",
        },
    ),
    (
        "twofa_invalid",
        ErrorMeta {
            http_status: 401,
            code: 2004,
            key: "errors.raw.twofa_invalid",
        },
    ),
    (
        "system_not_initialized",
        ErrorMeta {
            http_status: 403,
            code: 3001,
            key: "errors.codes.3001",
        },
    ),
    (
        "system_already_initialized",
        ErrorMeta {
            http_status: 403,
            code: 3003,
            key: "errors.codes.3003",
        },
    ),
    (
        "publish_failed",
        ErrorMeta {
            http_status: 500,
            code: 4001,
            key: "errors.codes.4001",
        },
    ),
    (
        "initialization_failed",
        ErrorMeta {
            http_status: 500,
            code: 5000,
            key: "errors.codes.5000",
        },
    ),
    (
        "invalid_model_output",
        ErrorMeta {
            http_status: 400,
            code: 4101,
            key: "errors.labels.invalid_model_output",
        },
    ),
    (
        "qa_circuit_open",
        ErrorMeta {
            http_status: 400,
            code: 4102,
            key: "errors.labels.qa_circuit_open",
        },
    ),
    (
        "budget_exhausted",
        ErrorMeta {
            http_status: 400,
            code: 4103,
            key: "errors.labels.budget_exhausted",
        },
    ),
    (
        "task_aborted",
        ErrorMeta {
            http_status: 400,
            code: 4104,
            key: "errors.labels.task_aborted",
        },
    ),
    (
        "llm_request_failed",
        ErrorMeta {
            http_status: 500,
            code: 4201,
            key: "errors.labels.llm_request_failed",
        },
    ),
    (
        "llm_timeout",
        ErrorMeta {
            http_status: 504,
            code: 4202,
            key: "errors.labels.llm_timeout",
        },
    ),
    (
        "embedding_failed",
        ErrorMeta {
            http_status: 500,
            code: 4301,
            key: "errors.labels.embedding_failed",
        },
    ),
    (
        "container_restart",
        ErrorMeta {
            http_status: 500,
            code: 5001,
            key: "errors.labels.container_restart",
        },
    ),
];

pub fn get_error(error_id: &str) -> ErrorMeta {
    for (id, meta) in ERRORS {
        if *id == error_id {
            return *meta;
        }
    }
    ERRORS[0].1
}

pub fn key_for_code(code: i32) -> Option<String> {
    for (_, meta) in ERRORS {
        if meta.code == code {
            return Some(meta.key.to_string());
        }
    }
    if (1000..6000).contains(&code) {
        return Some(format!("errors.codes.{code}"));
    }
    None
}
