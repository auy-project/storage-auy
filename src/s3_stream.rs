//! Streaming de upload/download e mapeamento de resposta do backend S3.

#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo interno; pub(crate) preserva a fronteira contra unreachable_pub"
)]
#![allow(
    clippy::disallowed_macros,
    reason = "macros gerados pela expansão de tokio::select!, nunca invocados pelo código"
)]
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use aws_sdk_s3::config::http::HttpResponse;
use aws_sdk_s3::error::SdkError;
use aws_sdk_s3::operation::put_object::{PutObjectError, PutObjectOutput};
use aws_sdk_s3::primitives::ByteStream;
use bytes::Bytes;
use commons_auy::auy_trace_result;
use futures_core::Stream;
use http_body::{Body as HttpBody, Frame};
use tokio::io::AsyncBufRead;
use tokio::sync::mpsc;

use crate::contract::{Error, Etag};
use crate::port::{BackendInfo, BackendPut, Body, BodyStream};
use crate::s3::map_sdk_error;

pub(crate) struct UploadBody {
    receiver: mpsc::Receiver<Result<Bytes, Error>>,
}

impl UploadBody {
    pub(crate) fn new(receiver: mpsc::Receiver<Result<Bytes, Error>>) -> Self {
        Self { receiver }
    }
}

impl HttpBody for UploadBody {
    type Data = Bytes;
    type Error = Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        match self.receiver.poll_recv(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Ready(Some(Ok(bytes))) => Poll::Ready(Some(Ok(Frame::data(bytes)))),
            Poll::Ready(Some(Err(error))) => Poll::Ready(Some(Err(error))),
        }
    }
}

pub(crate) async fn pump_upload<F>(
    send: F,
    body: Body<'_>,
    channel: mpsc::Sender<Result<Bytes, Error>>,
    expected: u64,
) -> Result<(F::Output, u64), Error>
where
    F: Future<Output = Result<PutObjectOutput, SdkError<PutObjectError, HttpResponse>>>,
{
    auy_trace_result!(internal, "storage", "storage.s3.stream_upload", {
        pump_upload_inner(send, body, channel, expected).await
    })
}

async fn pump_upload_inner<F>(
    send: F,
    body: Body<'_>,
    channel: mpsc::Sender<Result<Bytes, Error>>,
    expected: u64,
) -> Result<(F::Output, u64), Error>
where
    F: Future<Output = Result<PutObjectOutput, SdkError<PutObjectError, HttpResponse>>>,
{
    let mut send = Box::pin(send);
    let mut body = Box::pin(body);
    let mut count = 0_u64;
    let mut pending: Option<Bytes> = None;
    loop {
        if let Some(chunk) = pending.take() {
            let permit = channel.reserve();
            tokio::select! {
                output = &mut send => return Ok((output, count)),
                permit = permit => {
                    match permit {
                        Ok(permit) => permit.send(Ok(chunk)),
                        Err(_) => return Ok((send.await, count)),
                    }
                    continue;
                }
            }
        }
        tokio::select! {
            output = &mut send => return Ok((output, count)),
            next = std::future::poll_fn(|cx| body.as_mut().poll_next(cx)) => {
                let maybe_chunk = accept_next(next, &mut count, expected)?;
                if let Some(chunk) = maybe_chunk {
                    pending = Some(chunk);
                } else {
                    drop(channel);
                    return Ok((send.await, count));
                }
            }
        }
    }
}

fn accept_next(
    next: Option<Result<Bytes, Error>>,
    count: &mut u64,
    expected: u64,
) -> Result<Option<Bytes>, Error> {
    let Some(item) = next else {
        return Ok(None);
    };
    let chunk = item?;
    let len = u64::try_from(chunk.len()).map_err(|_| Error::TooLarge)?;
    *count = count.checked_add(len).ok_or(Error::TooLarge)?;
    if *count > expected {
        return Err(Error::IntegrityMismatch);
    }
    Ok(Some(chunk))
}

pub(crate) fn map_put_result(
    result: Result<PutObjectOutput, SdkError<PutObjectError, HttpResponse>>,
    count: u64,
    opts: &BackendPut,
) -> Result<BackendInfo, Error> {
    traced_sync!(internal, "storage", "storage.s3.map_put", {
        let output = result.map_err(map_sdk_error)?;
        if opts.expected_size.is_some_and(|expected| expected != count) {
            return Err(Error::IntegrityMismatch);
        }
        let etag_text = output
            .e_tag()
            .filter(|value| !value.is_empty() && !value.chars().any(char::is_control))
            .ok_or(Error::IntegrityMismatch)?;
        let etag = Etag::try_new(etag_text.to_owned().into_boxed_str())?;
        Ok(BackendInfo {
            etag,
            size: count,
            digest: None,
            last_modified: None,
            media_type: opts.media_type.clone(),
            metadata: opts.metadata.clone(),
        })
    })
}

pub(crate) fn parse_content_range_total(raw: Option<&str>) -> Option<u64> {
    let value = raw?;
    let total = value.rsplit_once('/')?.1;
    total.parse::<u64>().ok()
}

pub(crate) struct AsyncReadStream {
    reader: Pin<Box<dyn AsyncBufRead + Send>>,
    done: bool,
}

impl AsyncReadStream {
    pub(crate) fn body_stream(stream: ByteStream) -> BodyStream<'static> {
        let reader = stream.into_async_read();
        Box::pin(Self {
            reader: Box::pin(reader),
            done: false,
        })
    }
}

impl Stream for AsyncReadStream {
    type Item = Result<Bytes, Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.done {
            return Poll::Ready(None);
        }
        let polled = self.reader.as_mut().poll_fill_buf(cx);
        let bytes = match polled {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Err(error)) => return Self::fail(&mut self.done, error),
            Poll::Ready(Ok(bytes)) => bytes,
        };
        let len = bytes.len();
        let out = Bytes::copy_from_slice(bytes);
        self.reader.as_mut().consume(len);
        if len == 0 {
            self.done = true;
            return Poll::Ready(None);
        }
        Poll::Ready(Some(Ok(out)))
    }
}

impl AsyncReadStream {
    fn fail(done: &mut bool, error: std::io::Error) -> Poll<Option<Result<Bytes, Error>>> {
        *done = true;
        Poll::Ready(Some(Err(Error::io(error))))
    }
}
