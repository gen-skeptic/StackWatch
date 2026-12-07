use std::time::Duration;

use axum::extract::{Form, FromRequest, FromRequestParts, Request};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use subtle::ConstantTimeEq;
use tower_sessions::Session;

use crate::config::BaseUrl;

use super::{errors::AppError, headers::same_origin, session::form_token};

pub(crate) struct ProtectedForm<T>(pub T);

#[derive(Deserialize)]
struct Fields<T> {
    csrf: String,
    #[serde(flatten)]
    values: T,
}

pub(crate) trait FormOrigin {
    fn form_origin(&self) -> &BaseUrl;
}

impl<T: DeserializeOwned + Send, S: FormOrigin + Send + Sync> FromRequest<S> for ProtectedForm<T> {
    type Rejection = Response;

    async fn from_request(request: Request, state: &S) -> Result<Self, Response> {
        if !same_site(request.headers(), state.form_origin()) {
            return Err(AppError::Forbidden.into_response());
        }
        let (mut parts, body) = request.into_parts();
        let session = Session::from_request_parts(&mut parts, state)
            .await
            .map_err(IntoResponse::into_response)?;
        let Form(form) = tokio::time::timeout(
            Duration::from_secs(5),
            Form::<Fields<T>>::from_request(Request::from_parts(parts, body), state),
        )
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT.into_response())?
        .map_err(IntoResponse::into_response)?;
        let expected = form_token(&session)
            .await
            .map_err(|_| AppError::Internal.into_response())?;
        if !bool::from(expected.as_bytes().ct_eq(form.csrf.as_bytes())) {
            return Err(AppError::Forbidden.into_response());
        }
        Ok(Self(form.values))
    }
}

fn same_site(headers: &HeaderMap, base: &BaseUrl) -> bool {
    same_origin(headers, base)
        && headers
            .get("sec-fetch-site")
            .is_none_or(|site| site == "same-origin")
}
