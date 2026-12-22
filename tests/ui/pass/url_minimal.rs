use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use futures_core::Stream;
use storage_auy::{
    BackendGet, BackendInfo, BackendKey, BackendList, BackendPut, Body, BoxFuture, ByteRange,
    Capabilities, Error, Etag, ListStream, Metadata, ObjectInfo, ObjectPath, PublicBaseUrl,
    Storage, StorageBackend, StorageLimits, StorageLimitsInput, StorageUrls, TokenClaims,
    TokenCodec, Ttl, UnixTime, UploadOptions, UploadPrecondition, UrlPolicy, UrlPolicyParts,
    WallClock,
};

struct EmptyList;

impl Stream for EmptyList {
    type Item = Result<ObjectInfo, Error>;
    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(None)
    }
}

struct Backend;

impl StorageBackend for Backend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            range: true,
            digest: true,
            conditional_write: true,
        }
    }

    fn put<'a>(
        &'a self,
        _key: BackendKey,
        _body: Body<'a>,
        _opts: BackendPut,
    ) -> BoxFuture<'a, Result<BackendInfo, Error>> {
        Box::pin(async { Err(Error::NotFound) })
    }

    fn get(&self, _key: BackendKey, _range: Option<ByteRange>) -> BoxFuture<'_, BackendGet<'_>> {
        Box::pin(async { Err(Error::NotFound) })
    }

    fn head(&self, _key: BackendKey) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        Box::pin(async { Err(Error::NotFound) })
    }

    fn delete(&self, _key: BackendKey) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    fn list(&self, _query: BackendList) -> ListStream<'_> {
        Box::pin(EmptyList)
    }

    fn promote(
        &self,
        _from: BackendKey,
        _to: BackendKey,
        _observed: Etag,
    ) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        Box::pin(async { Err(Error::NotFound) })
    }
}

struct Clock;

impl WallClock for Clock {
    fn now_unix(&self) -> Result<UnixTime, Error> {
        Ok(UnixTime::from_unix_seconds(100))
    }
}

struct Codec;

impl TokenCodec for Codec {
    fn seal(&self, _claims: &TokenClaims) -> Result<String, Error> {
        Ok("tok".to_owned())
    }

    fn open(&self, _token: &str) -> Result<TokenClaims, Error> {
        Err(Error::TokenInvalid)
    }
}

fn main() {
    let Ok(limits) = StorageLimits::new(StorageLimitsInput {
        max_object_size: 1024,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 1000,
        max_token_bytes: 8192,
        max_ttl_seconds: 31_536_000,
    }) else {
        return;
    };
    let Ok(upload_ttl) = Ttl::try_new(60) else {
        return;
    };
    let Ok(download_ttl) = Ttl::try_new(120) else {
        return;
    };
    let Ok(max_ttl) = Ttl::try_new(300) else {
        return;
    };
    let Ok(public_base) = PublicBaseUrl::parse("https://media.example/_storage/") else {
        return;
    };
    let Ok(policy) = UrlPolicy::new(UrlPolicyParts {
        upload_ttl,
        download_ttl,
        max_ttl,
        public_base,
    }) else {
        return;
    };
    let storage = Storage::new(Arc::new(Backend), limits);
    let clock: Arc<dyn WallClock> = Arc::new(Clock);
    let codec: Arc<dyn TokenCodec> = Arc::new(Codec);
    let urls = StorageUrls::new(storage, clock, codec, policy);
    let Ok(path) = ObjectPath::parse("a/b.bin") else {
        return;
    };
    let opts = UploadOptions {
        media_type: None,
        metadata: Metadata::empty(),
        max_size: Some(100),
        precondition: UploadPrecondition::CreateOnly,
        expected_size: None,
        expected_digest: None,
    };
    let _url = urls.upload_url(path, opts);
}
