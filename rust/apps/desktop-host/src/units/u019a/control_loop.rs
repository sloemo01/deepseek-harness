use super::{DesktopServices, RequestAdmission};
use dsh_host::{
    control::{self, HostEvent, RequestId, ShellMessage},
    shutdown::Trigger,
};
use dsh_prelude::{
    anyhow::Result,
    futures::{
        FutureExt, StreamExt,
        future::{AbortHandle, Abortable, BoxFuture},
        stream::FuturesUnordered,
    },
    tokio::{self, io::AsyncBufRead},
};
use std::{collections::HashMap, future::Future};

/// Read a valid shell message, ignoring unsupported or malformed command frames.
pub async fn read_message(
    reader: &mut (impl AsyncBufRead + Unpin),
) -> Result<Option<ShellMessage>> {
    let mut frame = Vec::new();
    while control::read_frame(reader, &mut frame).await?.is_some() {
        if let Some(message) = ShellMessage::decode(&frame)? {
            return Ok(Some(message));
        }
    }
    Ok(None)
}

type Reply = (HostEvent, Option<(RequestId, u64)>);

/// Drive correlated requests on an already authenticated control channel.
/// The caller owns server draining and the final shutdown acknowledgement.
pub async fn serve_control(
    reader: &mut (impl AsyncBufRead + Unpin),
    mut send: impl AsyncFnMut(HostEvent) -> Result<()>,
    signals: impl Future<Output = u8>,
    admission: &RequestAdmission,
    services: &dyn DesktopServices,
) -> Result<Trigger> {
    let _stop = StopOnDrop(admission);
    tokio::pin!(signals);
    let mut pending: FuturesUnordered<BoxFuture<'_, Reply>> = FuturesUnordered::new();
    let mut drags: HashMap<RequestId, (u64, AbortHandle)> = HashMap::new();
    let mut serial = 0_u64;
    loop {
        // A partial newline frame remains owned while replies overtake it.
        let incoming = read_message(reader);
        tokio::pin!(incoming);
        let message = loop {
            tokio::select! {
                biased;
                code = &mut signals => return Ok(Trigger::Signal(code)),
                Some((reply, drag)) = pending.next(), if !pending.is_empty() => {
                    if let Some((id, serial)) = drag {
                        if drags.get(&id).is_none_or(|(current, _)| *current != serial) {
                            continue;
                        }
                        drags.remove(&id);
                    }
                    tokio::select! {
                        code = &mut signals => return Ok(Trigger::Signal(code)),
                        outcome = send(reply) => outcome?,
                    }
                }
                message = &mut incoming => break message?,
            }
        };
        match message {
            None => return Ok(Trigger::Natural(1)),
            Some(ShellMessage::Shutdown) => return Ok(Trigger::Natural(0)),
            Some(ShellMessage::DesktopAuth(_)) => {}
            Some(ShellMessage::QuitInspection { request_id }) => {
                pending.push(
                    async move { (admission.quit_reply(request_id, services).await, None) }.boxed(),
                );
            }
            Some(ShellMessage::UpdateTasks { request_id, action }) => {
                pending.push(
                    async move {
                        (
                            admission.update_reply(request_id, action, services).await,
                            None,
                        )
                    }
                    .boxed(),
                );
            }
            Some(ShellMessage::FileDragCancel { request_id }) => {
                if let Some((_, operation)) = drags.get(&request_id) {
                    operation.abort();
                }
            }
            Some(ShellMessage::FileDragResource {
                request_id,
                address,
            }) => {
                serial = serial.wrapping_add(1);
                let revision = serial;
                let (handle, registration) = AbortHandle::new_pair();
                if let Some((_, replaced)) = drags.insert(request_id, (revision, handle)) {
                    replaced.abort();
                }
                pending.push(
                    async move {
                        let operation = admission.drag_reply(request_id, &address, services);
                        let reply = Abortable::new(operation, registration).await.unwrap_or(
                            HostEvent::FileDragResource {
                                request_id,
                                resource: None,
                                error: Some("File drag resource unavailable".into()),
                            },
                        );
                        (reply, Some((request_id, revision)))
                    }
                    .boxed(),
                );
            }
        }
    }
}

struct StopOnDrop<'a>(&'a RequestAdmission);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_host::control::{DragResource, UpdateTaskAction};
    use dsh_prelude::{
        async_trait,
        tokio::{
            io::{AsyncWriteExt, BufReader},
            sync::oneshot,
        },
    };
    use std::{future::pending, sync::Mutex, time::Duration};

    struct Services(Mutex<Option<oneshot::Sender<()>>>);

    #[async_trait]
    impl DesktopServices for Services {
        async fn active_tasks(&self) -> Result<bool> {
            Ok(false)
        }
        async fn scheduled_tasks(&self) -> Result<bool> {
            Ok(true)
        }
        async fn drag_resource(&self, _: &str) -> Result<Option<DragResource>> {
            if let Some(sender) = self.0.lock().unwrap().take() {
                let _ = sender.send(());
            }
            pending().await
        }
    }

    #[tokio::test]
    async fn lock_waiting_for_requests_does_not_block_cancel_or_quit_inspection() {
        let (shell, child) = tokio::io::duplex(4096);
        let (read, mut write) = tokio::io::split(child);
        let mut reader = BufReader::new(read);
        let admission = RequestAdmission::default();
        let admitted = admission.admit().unwrap();
        let (starting, entered) = oneshot::channel();
        let services = Services(Mutex::new(Some(starting)));
        let process = serve_control(
            &mut reader,
            async |event: HostEvent| {
                control::write_frame(&mut write, &event.encode()).await?;
                Ok(())
            },
            pending(),
            &admission,
            &services,
        );
        let drive = async {
            let (read, mut write) = tokio::io::split(shell);
            let mut reader = BufReader::new(read);
            let lock = RequestId::new(1).unwrap();
            let drag = RequestId::new(2).unwrap();
            let quit = RequestId::new(3).unwrap();
            for message in [
                ShellMessage::UpdateTasks {
                    request_id: lock,
                    action: UpdateTaskAction::Lock,
                },
                ShellMessage::FileDragResource {
                    request_id: drag,
                    address: "attachment:test".into(),
                },
            ] {
                control::write_frame(&mut write, &message.encode())
                    .await
                    .unwrap();
            }
            entered.await.unwrap();
            assert!(admission.admit().is_none());
            control::write_frame(
                &mut write,
                &ShellMessage::FileDragCancel { request_id: drag }.encode(),
            )
            .await
            .unwrap();
            let message = ShellMessage::QuitInspection { request_id: quit }.encode();
            write.write_all(&message[..6]).await.unwrap();
            let mut frame = Vec::new();
            control::read_frame(&mut reader, &mut frame)
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(HostEvent::decode(&frame).unwrap(), HostEvent::FileDragResource { request_id, error: Some(_), .. } if request_id == drag)
            );
            control::write_frame(&mut write, &message[6..])
                .await
                .unwrap();
            control::read_frame(&mut reader, &mut frame)
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(HostEvent::decode(&frame).unwrap(), HostEvent::QuitInspection { scheduled_tasks: true, request_id, .. } if request_id == quit)
            );
            drop(admitted);
            control::read_frame(&mut reader, &mut frame)
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(HostEvent::decode(&frame).unwrap(), HostEvent::UpdateTasks { active: false, request_id, .. } if request_id == lock)
            );
            control::write_frame(&mut write, &ShellMessage::Shutdown.encode())
                .await
                .unwrap();
        };
        let (result, _) = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(process, drive)
        })
        .await
        .unwrap();
        assert_eq!(result.unwrap(), Trigger::Natural(0));
        assert!(admission.admit().is_none());
    }
}
