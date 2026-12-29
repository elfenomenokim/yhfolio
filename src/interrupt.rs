//! Ctrl-C must not turn an unanswered request into an invitation to retry.
use crate::{
    entry::Lang,
    output::{Out, Ran},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use yhfolio::{Error, Result, Session, WriteProgress};

pub struct Interrupt {
    sent: Arc<AtomicBool>,
    rows: WriteProgress,
}

impl Interrupt {
    pub fn install(
        lang: Lang,
        json: bool,
        command: &'static str,
        profile: &str,
        apply: Option<bool>,
    ) -> Result<Self> {
        let sent = Arc::new(AtomicBool::new(false));
        let observed = Arc::clone(&sent);
        let rows = WriteProgress::default();
        let progress = rows.clone();
        let profile = profile.to_owned();
        ctrlc::set_handler(move || {
            let snapshot = progress.snapshot();
            let sent = observed.load(Ordering::SeqCst) || snapshot.attempted != 0;
            let text = if sent {
                lang.text("A change may have been sent. Check the portfolio before trying again.", "변경 요청이 전송됐을 수 있습니다. 다시 시도하기 전에 야후 포트폴리오를 확인하세요.")
            } else {
                lang.text("Nothing was saved.", "저장하지 않았습니다.")
            };
            let mut out = Out::new(json);
            if !json {
                eprintln!("\n{text}");
            }
            out.progress(snapshot, lang, command);
            if json {
                let ran = Ran {command, profile: Some(&profile), apply, changes_sent: u32::from(sent)};
                let error = if sent { Error::UnknownResult(text.to_owned()) } else { Error::Cancelled };
                out.finish(&ran, Some(&error));
            }
            std::process::exit(130);
        }).map_err(|_| "Couldn't set up terminal cancellation. Close this terminal and try again.")?;
        Ok(Self { sent, rows })
    }

    pub fn attach(&self, session: &mut Session) {
        session.track_writes(Arc::clone(&self.sent));
        session.track_progress(self.rows.clone());
    }

    pub fn next_action(&self) {
        self.sent.store(false, Ordering::SeqCst);
        self.rows.reset();
    }
}
