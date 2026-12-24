use attn_rt::CancelCtx;
use bytes::Bytes;
use futures_util::TryStreamExt;
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::body::Frame;
use hyper::header::{self, HeaderValue};
use hyper::{Response, StatusCode};

use super::{Error, File};

/// A body that fails ends the connection, so the client sees that the file was cut short.
pub type Served = Response<UnsyncBoxBody<Bytes, Error>>;

/// Answers with the part of the file that the `Range` header asks for.
pub async fn serve(ctx: &CancelCtx, range: Option<&HeaderValue>, file: &dyn File) -> Served {
    let info = file.info();
    let range = range.and_then(|range| range.to_str().ok());
    let Ok(asked) = requested_range(range.unwrap_or_default(), info.bytes) else {
        let mut refused = refusal(
            StatusCode::RANGE_NOT_SATISFIABLE,
            "the file does not hold that range",
        );
        put(
            &mut refused,
            header::CONTENT_RANGE,
            &format!("bytes */{}", info.bytes),
        );
        return refused;
    };
    let Asked {
        from,
        length,
        is_partial,
    } = asked;
    let content = match file.read(ctx, from, length).await {
        Ok(content) => content,
        Err(Error::Changed) => {
            return refusal(StatusCode::CONFLICT, &Error::Changed.to_string());
        }
        Err(err) => return refusal(StatusCode::BAD_GATEWAY, &err.to_string()),
    };
    let body = StreamBody::new(content.map_ok(Frame::data));
    let mut served = Response::new(body.boxed_unsync());
    put(
        &mut served,
        header::CONTENT_TYPE,
        served_type(&info.media_type),
    );
    put(&mut served, header::CONTENT_LENGTH, &length.to_string());
    put(&mut served, header::ACCEPT_RANGES, "bytes");
    if is_partial {
        let last = from + length - 1;
        let range = format!("bytes {from}-{last}/{}", info.bytes);
        put(&mut served, header::CONTENT_RANGE, &range);
        *served.status_mut() = StatusCode::PARTIAL_CONTENT;
    }
    served
}

fn put(served: &mut Served, name: header::HeaderName, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        served.headers_mut().insert(name, value);
    }
}

/// Go's http.Error.
fn refusal(status: StatusCode, why: &str) -> Served {
    let body = Full::from(format!("{why}\n")).map_err(|never| match never {});
    let mut refused = Response::new(body.boxed_unsync());
    *refused.status_mut() = status;
    put(
        &mut refused,
        header::CONTENT_TYPE,
        "text/plain; charset=utf-8",
    );
    put(&mut refused, header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    refused
}

fn served_type(media_type: &str) -> &str {
    let family = media_type.split('/').next().unwrap_or_default();
    if media_type != "image/svg+xml" && matches!(family, "image" | "video" | "audio") {
        return media_type;
    }
    "application/octet-stream"
}

#[derive(Debug, PartialEq, Eq)]
struct Asked {
    from: u64,
    length: u64,
    is_partial: bool,
}

struct NotHeld;

fn requested_range(header: &str, size: u64) -> Result<Asked, NotHeld> {
    let whole = Asked {
        from: 0,
        length: size,
        is_partial: false,
    };
    let part = |from, length| {
        Ok(Asked {
            from,
            length,
            is_partial: true,
        })
    };
    let spec = header.strip_prefix("bytes=");
    let spec = spec.filter(|spec| !spec.contains(','));
    let Some((first, last)) = spec.and_then(|spec| spec.trim().split_once('-')) else {
        return Ok(whole);
    };
    match (first, position(first), last, position(last)) {
        ("", _, _, Some(end)) => {
            if end == 0 || size == 0 {
                return Err(NotHeld);
            }
            let length = end.min(size);
            part(size - length, length)
        }
        (_, Some(start), "", _) if start < size => part(start, size - start),
        (_, Some(start), _, Some(end)) if start <= end && start < size => {
            part(start, end.min(size - 1) - start + 1)
        }
        (_, Some(_), "", _) => Err(NotHeld),
        (_, Some(start), _, Some(end)) if start <= end => Err(NotHeld),
        _ => Ok(whole),
    }
}

fn position(digits: &str) -> Option<u64> {
    let is_number = digits.bytes().all(|byte| byte.is_ascii_digit());
    let position: i64 = digits.parse().ok().filter(|_| is_number)?;
    u64::try_from(position).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_header_asks_for_the_bytes_rfc_9110_says_it_does() {
        let whole = |length| Some((0, length, false));
        let part = |from, length| Some((from, length, true));
        for (header, size, want) in [
            ("", 100, whole(100)),
            ("bytes=0-1", 100, part(0, 2)),
            ("bytes=10-19", 100, part(10, 10)),
            ("bytes=10-", 100, part(10, 90)),
            ("bytes=99-", 100, part(99, 1)),
            ("bytes=90-500", 100, part(90, 10)),
            ("bytes=0-9223372036854775807", 100, part(0, 100)),
            ("bytes=0-9223372036854775808", 100, whole(100)),
            ("bytes=-10", 100, part(90, 10)),
            ("bytes=-500", 100, part(0, 100)),
            ("bytes=100-", 100, None),
            ("bytes=100-200", 100, None),
            ("bytes=-0", 100, None),
            ("bytes=0-", 0, None),
            ("bytes=-5", 0, None),
            ("bytes=5-2", 100, whole(100)),
            ("bytes=0-1,5-6", 100, whole(100)),
            ("bytes=a-b", 100, whole(100)),
            ("bytes=-", 100, whole(100)),
            ("bytes=+1-2", 100, whole(100)),
            ("lines=0-1", 100, whole(100)),
        ] {
            let asked = requested_range(header, size).ok();
            let asked = asked.map(|asked| (asked.from, asked.length, asked.is_partial));
            assert_eq!(asked, want, "{header:?} of {size} bytes");
        }
    }
}
