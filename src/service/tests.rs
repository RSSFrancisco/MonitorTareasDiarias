use chrono::Local;
use image::{ColorType, codecs::jpeg::JpegEncoder};

use super::*;
use crate::model::Session;

const TEST_PASSWORD: &str = "clave-para-pruebas";

fn send(controller: &mut ServiceController, session: &Session, action: Action) -> Response {
    controller.dispatch(Request { token: Some(session.token.clone()), action })
}

fn signIn(controller: &mut ServiceController, username: &str) -> anyhow::Result<Session> {
    let action = Action::Login { username: username.into(), password: TEST_PASSWORD.into() };
    let reply = controller.dispatch(Request { token: None, action })?;
    let Reply::SignedIn(session) = reply else { anyhow::bail!("Se esperaba una sesión.") };
    Ok(session)
}

fn assertError(response: Response, kind: ErrorKind) {
    match response {
        Err(error) => assert_eq!(error.kind, kind, "{error}"),
        Ok(_) => panic!("Se esperaba el error {kind:?}"),
    }
}

fn createUser(controller: &mut ServiceController, administrator: &Session, username: &str) -> anyhow::Result<Session> {
    let action = Action::CreateUser { username: username.into(), password: TEST_PASSWORD.into() };
    assert!(matches!(send(controller, administrator, action)?, Reply::Saved));
    signIn(controller, username)
}

#[test]
fn restrictsReportsToTheirOwnerAndEditsToTheAdministrator() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    initialize(folder.path(), "admin", TEST_PASSWORD)?;
    assert!(initialize(folder.path(), "otro-admin", TEST_PASSWORD).is_err());
    let paths = DataPaths::new(folder.path());
    let mut controller = ServiceController::new(Store::open(&paths.databasePath())?)?;
    let administrator = signIn(&mut controller, "admin")?;
    let analyst = createUser(&mut controller, &administrator, "analista")?;
    let colleague = createUser(&mut controller, &administrator, "colega")?;

    let mut bytes = Vec::new();
    JpegEncoder::new(&mut bytes).encode(&[255, 255, 255], 1, 1, ColorType::Rgb8.into())?;
    let action = Action::SaveCapture { monitor: "Principal".into(), image: Jpeg(bytes.clone()) };
    assert!(matches!(send(&mut controller, &analyst, action)?, Reply::Saved));

    let date = Local::now().date_naive().to_string();
    let reply = send(&mut controller, &administrator, Action::ListReports { date: date.clone() })?;
    let Reply::Reports(reports) = reply else { anyhow::bail!("Se esperaba la lista de reportes.") };
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].username, "analista");
    let report_id = reports[0].id;
    assertError(send(&mut controller, &colleague, Action::OpenReport { report_id }), ErrorKind::NotFound);
    let reply = send(&mut controller, &analyst, Action::OpenReport { report_id })?;
    let Reply::Report(report) = reply else { anyhow::bail!("Se esperaba el reporte del usuario.") };
    assert_eq!(report.captures.len(), 1);
    let capture_id = report.captures[0].id;
    assertError(send(&mut controller, &colleague, Action::GetImage { capture_id }), ErrorKind::NotFound);
    let reply = send(&mut controller, &analyst, Action::GetImage { capture_id })?;
    let Reply::Image(image) = reply else { anyhow::bail!("Se esperaba la imagen del reporte.") };
    assert_eq!(image.0, bytes);

    let describe = || Action::UpdateReportDescription { report_id, revision: 0, description: "Seguimiento del día".into() };
    assertError(send(&mut controller, &analyst, describe()), ErrorKind::Forbidden);
    assertError(controller.dispatch(Request { token: None, action: describe() }), ErrorKind::Unauthorized);
    assert!(matches!(send(&mut controller, &administrator, describe())?, Reply::Saved));
    assertError(send(&mut controller, &administrator, describe()), ErrorKind::Conflict);
    drop(controller);

    let mut reopened = ServiceController::new(Store::open(&paths.databasePath())?)?;
    let analyst = signIn(&mut reopened, "analista")?;
    let reply = send(&mut reopened, &analyst, Action::OpenReport { report_id })?;
    let Reply::Report(report) = reply else { anyhow::bail!("Se esperaba el reporte guardado.") };
    assert_eq!(report.description, "Seguimiento del día");
    assert_eq!(report.revision, 1);
    assert_eq!(report.last_edit.context("Falta el registro de edición")?.username, "admin");
    assert!(matches!(send(&mut reopened, &analyst, Action::Logout)?, Reply::Saved));
    assertError(send(&mut reopened, &analyst, Action::ListReports { date }), ErrorKind::Unauthorized);
    Ok(())
}
