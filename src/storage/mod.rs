use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};

use crate::model::{Account, CaptureInfo, Report, ReportEdit, ReportSummary, Role};

pub(crate) struct Store(Connection);

pub(crate) enum EditOutcome {
    Saved,
    NotFound,
    Conflict,
}

impl Store {
    pub(crate) fn open(path: &Path) -> anyhow::Result<Self> {
        let mut connection = Connection::open(path)?;
        connection.pragma_update(None, "foreign_keys", true)?;
        let migration = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = migration.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            0 => {
                migration.execute_batch(include_str!("schema.sql"))?;
                migration.pragma_update(None, "user_version", 1)?;
            }
            1 => {}
            _ => anyhow::bail!("La versión de SQLite del proyecto es más nueva que este servicio."),
        }
        migration.commit()?;
        Ok(Self(connection))
    }

    pub(crate) fn bootstrapAdministrator(&self, username: &str, hash: &str) -> rusqlite::Result<bool> {
        let inserted = self.0.execute(
            "INSERT INTO users (username, password_hash, role)
             SELECT ?1, ?2, 'administrator' WHERE NOT EXISTS (SELECT 1 FROM users)",
            params![username, hash],
        )?;
        Ok(inserted == 1)
    }

    pub(crate) fn createUser(&self, username: &str, hash: &str) -> rusqlite::Result<bool> {
        let inserted = self.0.execute(
            "INSERT INTO users (username, password_hash, role) VALUES (?1, ?2, 'user')
             ON CONFLICT(username) DO NOTHING",
            params![username, hash],
        )?;
        Ok(inserted == 1)
    }

    pub(crate) fn findAccount(&self, username: &str) -> rusqlite::Result<Option<(Account, String)>> {
        self.0.query_row(
            "SELECT id, username, role, password_hash FROM users WHERE username = ?1",
            [username],
            |row| {
                let role = match row.get::<_, String>(2)?.as_str() {
                    "administrator" => Role::Administrator,
                    "user" => Role::User,
                    _ => return Err(rusqlite::Error::InvalidQuery),
                };
                let account = Account { id: row.get(0)?, username: row.get(1)?, role };
                Ok((account, row.get(3)?))
            },
        ).optional()
    }

    pub(crate) fn saveCapture(
        &mut self,
        user_id: i64,
        date: &str,
        captured_at: i64,
        monitor: &str,
        jpeg: &[u8],
    ) -> rusqlite::Result<()> {
        // El reporte se crea junto con su primera imagen en la misma transacción.
        let transaction = self.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO reports (user_id, report_date) VALUES (?1, ?2)
             ON CONFLICT(user_id, report_date) DO NOTHING",
            params![user_id, date],
        )?;
        transaction.execute(
            "INSERT INTO captures (report_id, captured_at, monitor, jpeg)
             SELECT id, ?3, ?4, ?5 FROM reports WHERE user_id = ?1 AND report_date = ?2",
            params![user_id, date, captured_at, monitor, jpeg],
        )?;
        transaction.commit()
    }

    pub(crate) fn listReports(&self, account: &Account, date: &str) -> rusqlite::Result<Vec<ReportSummary>> {
        let mut statement = self.0.prepare(
            "SELECT r.id, u.username, r.report_date,
                    (SELECT COUNT(*) FROM captures WHERE report_id = r.id)
             FROM reports r JOIN users u ON u.id = r.user_id
             WHERE r.report_date = ?1 AND (r.user_id = ?2 OR ?3)
             ORDER BY u.username",
        )?;
        statement.query_map(params![date, account.id, account.isAdministrator()], readReportSummary)?.collect()
    }

    pub(crate) fn openReport(&self, account: &Account, report_id: i64) -> rusqlite::Result<Option<Report>> {
        let report = self.0.query_row(
            "SELECT r.id, u.username, r.report_date,
                    (SELECT COUNT(*) FROM captures WHERE report_id = r.id), r.description, r.revision
             FROM reports r JOIN users u ON u.id = r.user_id
             WHERE r.id = ?1 AND (r.user_id = ?2 OR ?3)",
            params![report_id, account.id, account.isAdministrator()],
            |row| Ok((readReportSummary(row)?, row.get(4)?, row.get(5)?)),
        ).optional()?;

        let Some((summary, description, revision)) = report else {
            return Ok(None);
        };
        let mut statement = self.0.prepare(
            "SELECT id, captured_at, monitor FROM captures WHERE report_id = ?1 ORDER BY captured_at, id",
        )?;
        let captures = statement.query_map([report_id], |row| {
            Ok(CaptureInfo { id: row.get(0)?, captured_at: row.get(1)?, monitor: row.get(2)? })
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
        let last_edit = self.0.query_row(
            "SELECT u.username, e.edited_at FROM report_edits e JOIN users u ON u.id = e.editor_id
             WHERE e.report_id = ?1 AND e.revision = ?2",
            params![report_id, revision],
            |row| Ok(ReportEdit { username: row.get(0)?, edited_at: row.get(1)? }),
        ).optional()?;
        Ok(Some(Report { summary, description, revision, last_edit, captures }))
    }

    pub(crate) fn readImage(&self, account: &Account, capture_id: i64) -> rusqlite::Result<Option<Vec<u8>>> {
        self.0.query_row(
            "SELECT c.jpeg FROM captures c JOIN reports r ON r.id = c.report_id
             WHERE c.id = ?1 AND (r.user_id = ?2 OR ?3)",
            params![capture_id, account.id, account.isAdministrator()],
            |row| row.get(0),
        ).optional()
    }

    pub(crate) fn updateReportDescription(
        &mut self,
        report_id: i64,
        revision: i64,
        editor_id: i64,
        description: &str,
        edited_at: i64,
    ) -> rusqlite::Result<EditOutcome> {
        // El número de revisión protege los cambios de otros administradores.
        let transaction = self.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = transaction.execute(
            "UPDATE reports SET description = ?1, revision = revision + 1 WHERE id = ?2 AND revision = ?3",
            params![description, report_id, revision],
        )?;
        if updated == 0 {
            let exists: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM reports WHERE id = ?1)", [report_id], |row| row.get(0),
            )?;
            return Ok(if exists { EditOutcome::Conflict } else { EditOutcome::NotFound });
        }
        transaction.execute(
            "INSERT INTO report_edits (report_id, revision, editor_id, edited_at, description)
             SELECT id, revision, ?2, ?3, description FROM reports WHERE id = ?1",
            params![report_id, editor_id, edited_at],
        )?;
        transaction.commit()?;
        Ok(EditOutcome::Saved)
    }
}

fn readReportSummary(row: &Row<'_>) -> rusqlite::Result<ReportSummary> {
    Ok(ReportSummary { id: row.get(0)?, username: row.get(1)?, date: row.get(2)?, capture_count: row.get(3)? })
}
