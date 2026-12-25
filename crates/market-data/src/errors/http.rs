//! Shared HTTP transport errors, without exposing request URLs or response bodies.

use reqwest::{RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;

use super::MarketDataError;

fn failure(provider: &str, message: impl Into<String>) -> MarketDataError {
    MarketDataError::ProviderError {
        provider: provider.to_owned(),
        message: message.into(),
    }
}

pub(crate) fn request_error(provider: &str, error: reqwest::Error) -> MarketDataError {
    if error.is_timeout() {
        MarketDataError::Timeout {
            provider: provider.to_owned(),
        }
    } else if let Some(status) = error.status() {
        status_error(provider, status)
    } else if error.is_decode() {
        failure(provider, "Invalid provider response.")
    } else if error.is_body() {
        failure(provider, "Could not read the provider response.")
    } else {
        failure(provider, "Could not connect to the provider.")
    }
}

fn status_error(provider: &str, status: StatusCode) -> MarketDataError {
    if status == StatusCode::TOO_MANY_REQUESTS {
        MarketDataError::RateLimited {
            provider: provider.to_owned(),
        }
    } else {
        failure(provider, format!("HTTP {status}"))
    }
}

/// Do not consume the body: some providers interpret non-2xx responses as
/// domain-specific results (e.g. AMFI's empty history windows).
pub(crate) async fn send(
    provider: &str,
    request: RequestBuilder,
) -> Result<Response, MarketDataError> {
    let response = request
        .send()
        .await
        .map_err(|error| request_error(provider, error))?;
    if response.status() == StatusCode::TOO_MANY_REQUESTS {
        return Err(status_error(provider, response.status()));
    }
    Ok(response)
}

pub(crate) fn success(provider: &str, response: Response) -> Result<Response, MarketDataError> {
    if response.status().is_success() {
        Ok(response)
    } else {
        Err(status_error(provider, response.status()))
    }
}

pub(crate) async fn text(provider: &str, response: Response) -> Result<String, MarketDataError> {
    response
        .text()
        .await
        .map_err(|error| request_error(provider, error))
}

pub(crate) async fn json<T: DeserializeOwned>(
    provider: &str,
    response: Response,
) -> Result<T, MarketDataError> {
    response
        .json()
        .await
        .map_err(|error| request_error(provider, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errors::RetryClass;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn server(status: &str, body: &str) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0; 4096];
            let _ = socket.read(&mut buf).await.unwrap();
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        (format!("http://{address}/?key=SECRET"), task)
    }

    #[tokio::test]
    async fn status_errors_have_correct_retry_class_and_do_not_echo_secrets() {
        for (status, limited) in [("429 Too Many Requests", true), ("403 Forbidden", false)] {
            let (url, task) = server(status, "SECRET in error body").await;
            let client = wealthfolio_http::client_builder()
                .no_proxy()
                .build()
                .unwrap();
            let result = send("TEST", client.get(url))
                .await
                .and_then(|r| success("TEST", r));
            let error = result.unwrap_err();
            assert_eq!(
                matches!(error, MarketDataError::RateLimited { .. }),
                limited
            );
            assert_eq!(error.retry_class(), RetryClass::NextProvider);
            assert!(!format!("{error:?} {error}").contains("SECRET"));
            task.await.unwrap();
        }
    }

    #[tokio::test]
    async fn raw_response_is_available_for_provider_specific_handling() {
        let (url, task) = server("400 Bad Request", "No history").await;
        let client = wealthfolio_http::client_builder()
            .no_proxy()
            .build()
            .unwrap();
        let response = send("TEST", client.get(url)).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(text("TEST", response).await.unwrap(), "No history");
        task.await.unwrap();
    }

    #[tokio::test]
    async fn transport_timeout_is_classified_without_exposing_url() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });
        let client = wealthfolio_http::client_builder()
            .no_proxy()
            .timeout(std::time::Duration::from_millis(100))
            .build()
            .unwrap();
        let error = send("TEST", client.get(format!("http://{address}/?key=SECRET")))
            .await
            .unwrap_err();
        assert!(matches!(error, MarketDataError::Timeout { .. }));
        assert_eq!(error.retry_class(), RetryClass::FailoverWithPenalty);
        assert!(!format!("{error:?} {error}").contains("SECRET"));
        task.abort();
    }

    #[tokio::test]
    async fn json_decode_error_is_sanitized() {
        let (url, task) = server("200 OK", "SECRET invalid JSON").await;
        let client = wealthfolio_http::client_builder()
            .no_proxy()
            .build()
            .unwrap();
        let response = success("TEST", send("TEST", client.get(url)).await.unwrap()).unwrap();
        let error = json::<serde_json::Value>("TEST", response)
            .await
            .unwrap_err();
        assert!(matches!(error, MarketDataError::ProviderError { .. }));
        assert!(!format!("{error:?} {error}").contains("SECRET"));
        task.await.unwrap();
    }
}
