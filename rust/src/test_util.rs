use std::io::{Cursor, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tiny_http::{Header, Request, Response, Server, StatusCode};

use crate::api::Api;

pub const SITE_INFO_XML: &str = r#"<KEY name="fullname"><VALUE>Name</VALUE></KEY><KEY name="userid"><VALUE>1</VALUE></KEY>"#;
pub const INVALID_TOKEN_JSON: &str = r#"{"exception":"moodle_exception","errorcode":"invalidtoken","message":"bad"}"#;
pub const ACCESS_ERROR_JSON: &str = r#"{"exception":"moodle_exception","errorcode":"nopermission","message":"no access"}"#;

const INTERRUPTED: StatusCode = StatusCode(999);

pub type FakeResponse = Response<Cursor<Vec<u8>>>;

/// Local HTTP server that answers with the result of a function, given the request and the number of requests received
pub struct FakeServer {
    server: Arc<Server>,
    requests: Arc<AtomicUsize>,
}

impl FakeServer {
    pub fn start(answer: impl Fn(&Request, usize) -> FakeResponse + Send + Sync + 'static) -> Self {
        let server = Arc::new(Server::http("127.0.0.1:0").unwrap());
        let requests = Arc::new(AtomicUsize::new(0));
        let (thread_server, counter) = (server.clone(), requests.clone());
        std::thread::spawn(move || {
            for request in thread_server.incoming_requests() {
                let count = counter.fetch_add(1, Ordering::SeqCst) + 1;
                let response = answer(&request, count);
                if response.status_code() == INTERRUPTED {
                    // The length of the second chunk is not valid
                    let body = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\na\r\nincomplete\r\nerror\r\n";
                    let mut writer = request.into_writer();
                    let _ = writer.write_all(body.as_bytes()).and_then(|()| writer.flush());
                } else {
                    let _ = request.respond(response);
                }
            }
        });
        Self { server, requests }
    }

    pub fn ok(body: &str) -> FakeResponse {
        Response::from_data(body.as_bytes().to_vec())
    }

    pub fn status(code: u16) -> FakeResponse {
        Self::ok("").with_status_code(code)
    }

    pub fn header(name: &str, value: &str) -> Header {
        Header::from_bytes(name, value).unwrap()
    }

    /// Response that fails after sending part of the body
    pub fn interrupted() -> FakeResponse {
        Self::ok("").with_status_code(INTERRUPTED)
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.server.server_addr())
    }

    pub fn api(&self, token: &str) -> Api {
        Api::with_url(self.url(), token.into()).unwrap()
    }

    pub fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.server.unblock();
    }
}
