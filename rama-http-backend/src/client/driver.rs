//! Completion of the scoped driver behind a streaming HTTP client.

use rama_core::{
    extensions::Extensions,
    graceful::{Cause, Scope},
};
use rama_net::conn::ConnectionHealthWatcher;
use std::sync::Arc;
use tokio::{sync::watch, task::JoinError};

/// Terminal observations of a scoped HTTP connection driver.
#[derive(Debug, Clone)]
pub enum DriverTermination {
    /// The protocol completed or reported a connection error.
    Completed(rama_http_core::Result<()>),
    /// The hard phase interrupted the task.
    Aborted(Option<Cause>),
    /// The runtime failed to join the task.
    Join(Arc<JoinError>),
    /// The runtime stopped before it could publish the join result.
    Interrupted,
}

/// A cloneable observer. Waiting for completion never holds the connection's
/// scope open. The owner observes the task even if all callers leave.
#[derive(Clone, Debug)]
pub struct DriverCompletion(watch::Receiver<Option<DriverTermination>>);

impl DriverCompletion {
    pub(super) fn spawn(
        scope: &Scope,
        extensions: &Extensions,
        driver: impl Future<Output = rama_http_core::Result<()>> + Send + 'static,
    ) -> Self {
        let health = extensions.get_arc_or_insert(Arc::<ConnectionHealthWatcher>::default);
        let task = scope.spawn_task(driver);
        let weak = scope.clone_weak();
        let (publish, result) = watch::channel(None);
        // Join the protocol task even during the hard phase. The waiter owns
        // neither the service nor a strong reference to its connection.
        scope.spawn_task_to_completion(async move {
            let outcome = match task.await {
                Ok(Some(result)) => {
                    if let Err(error) = &result {
                        super::conn::log_connection_termination(error);
                    }
                    DriverTermination::Completed(result)
                }
                Ok(None) => DriverTermination::Aborted(weak.abort_cause()),
                Err(error) => DriverTermination::Join(Arc::new(error)),
            };
            health.mark_broken();
            drop(publish.send_replace(Some(outcome)));
        });
        Self(result)
    }

    /// Return the observed termination, if the driver has finished.
    pub fn terminal(&self) -> Option<DriverTermination> {
        self.0.borrow().clone().or_else(|| {
            self.0
                .has_changed()
                .is_err()
                .then_some(DriverTermination::Interrupted)
        })
    }

    /// Wait for the original task's terminal outcome. Canceling this wait
    /// leaves the join and all other observers intact.
    pub async fn wait(&self) -> DriverTermination {
        let mut result = self.0.clone();
        loop {
            if let Some(termination) = result.borrow_and_update().clone() {
                return termination;
            }
            if result.changed().await.is_err() {
                return DriverTermination::Interrupted;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rama_core::futures::FutureExt as _;

    #[tokio::test]
    async fn losing_a_waiter_does_not_cancel_the_driver() -> Result<(), DriverTermination> {
        let scope = Scope::new();
        let (send, receive) = tokio::sync::oneshot::channel();
        let observer = DriverCompletion::spawn(&scope, &Extensions::new(), async move {
            let _result = receive.await;
            Ok(())
        });
        if let Some(end) = observer.wait().now_or_never() {
            return Err(end);
        }
        if send.send(()).is_err() {
            return Err(observer.wait().await);
        }
        let result = observer.clone().wait().await;
        if matches!(result, DriverTermination::Completed(Ok(())))
            && matches!(
                observer.terminal(),
                Some(DriverTermination::Completed(Ok(())))
            )
        {
            Ok(())
        } else {
            Err(result)
        }
    }

    #[tokio::test]
    async fn hard_shutdown_reports_the_original_cutoff() -> Result<(), DriverTermination> {
        let scope = Scope::new();
        let observer = DriverCompletion::spawn(&scope, &Extensions::new(), std::future::pending());
        scope.abort(Cause::Reason("driver test"));
        match observer.wait().await {
            DriverTermination::Aborted(Some(Cause::Reason("driver test"))) => Ok(()),
            other => Err(other),
        }
    }
}
