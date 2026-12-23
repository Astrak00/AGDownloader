//! Web interface to select the courses

use tiny_http::{Header, Method, Request, Response, Server};

use crate::browser;
use crate::courses::Course;
use crate::error::Error;
use crate::files::escape_html;

const ADDRESS: &str = "localhost:8888";
const SELECTOR_START: &str = include_str!("../assets/selector_start.html");
const SELECTOR_END: &str = include_str!("../assets/selector_end.html");
const SUBMITTED: &str = include_str!("../assets/submitted.html");

/// Shows the courses in the browser and waits until the user submits the selected ones
pub fn select(courses: &[Course]) -> Result<Vec<Course>, Error> {
    // Only accept connections from this computer
    let server = Server::http(ADDRESS).map_err(|e| Error::new(format!("Error starting the web interface: {e}")))?;
    browser::open(&format!("http://{ADDRESS}"));
    serve(&server, courses)
}

fn serve(server: &Server, courses: &[Course]) -> Result<Vec<Course>, Error> {
    loop {
        let mut request = server.recv().map_err(|e| Error::new(format!("Error in the web interface: {e}")))?;
        if request.url().split('?').next() != Some("/submit") {
            respond_html(request, selector_page(courses));
            continue;
        }
        if *request.method() != Method::Post {
            let location = Header::from_bytes("Location", "/").expect("valid header");
            let _ = request.respond(Response::empty(303).with_header(location));
            continue;
        }

        let mut body = Vec::new();
        if request.as_reader().read_to_end(&mut body).is_err() {
            let _ = request.respond(Response::from_string("Error parsing form").with_status_code(400));
            continue;
        }
        let selected = form_urlencoded::parse(&body)
            .filter(|(key, _)| key == "courses")
            .filter_map(|(_, name)| courses.iter().find(|course| course.name == name).cloned())
            .collect();
        respond_html(request, SUBMITTED.into());
        return Ok(selected);
    }
}

fn respond_html(request: Request, page: String) {
    let content_type = Header::from_bytes("Content-Type", "text/html; charset=utf-8").expect("valid header");
    let _ = request.respond(Response::from_string(page).with_header(content_type));
}

fn selector_page(courses: &[Course]) -> String {
    let mut page = String::from(SELECTOR_START);
    for course in courses {
        let (id, name) = (&course.id, escape_html(&course.name));
        page += &format!(
            r#" <label class="course-option" for="course{id}">
                <input type="checkbox" id="course{id}" name="courses" value="{name}" class="hidden-checkbox">
                <div class="checkmark">✓</div>
                <div class="course-title">{name}</div>
            </label>"#
        );
    }
    page + SELECTOR_END
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn submitted_courses_are_selected() {
        let courses = [("Redes & <más>", "1"), ("Física", "2"), ("Cálculo", "3")]
            .map(|(name, id)| Course { name: name.into(), id: id.into() });
        let server = Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.server_addr());
        let expected = [courses[0].clone(), courses[2].clone()];
        let thread = std::thread::spawn(move || serve(&server, &courses));

        let client = reqwest::Client::new();
        for path in ["/", "/submit"] {
            let page = client.get(format!("{url}{path}")).send().await.unwrap().text().await.unwrap();
            assert!(page.contains(r#"value="Redes &amp; &lt;más&gt;""#), "{page}");
        }
        let body = form_urlencoded::Serializer::new(String::new())
            .extend_pairs([("courses", "Redes & <más>"), ("courses", "Cálculo"), ("courses", "Unknown")])
            .finish();
        let page = client.post(format!("{url}/submit")).body(body).send().await.unwrap().text().await.unwrap();
        assert!(page.contains("Courses Selected Successfully"));
        assert_eq!(thread.join().unwrap().unwrap(), expected);
    }
}
