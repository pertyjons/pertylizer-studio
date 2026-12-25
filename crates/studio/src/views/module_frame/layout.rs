//! Places the title, rows and sockets.
use super::*;

impl ModuleFrame {
    pub(super) fn arrange_card(
        &self,
        cx: &mut ArrangeContext<'_>,
        size: Size,
    ) -> Result<(), RuntimeError> {
        let width = size.width();
        let height = size.height();
        let control_height = cx.metric(MetricRole::ControlHeight);
        let title_height = title_height(control_height);
        let actions_width = title_actions_width(control_height);
        let mut labels = Vec::new();
        for index in 0..cx.len() {
            if let Some((port, true)) = self.port(cx.measurement().key(index)?) {
                let label = cx.measure(index, Constraints::default())?;
                labels.push((port, label.width()));
            }
        }
        let (left, right) = self.rails(&labels);
        self.rails.set((left, right));
        for index in 0..cx.len() {
            let rect = match cx.measurement().key(index)? {
                "title" => {
                    let label = cx.measure(index, Constraints::default())?;
                    Rect::new(
                        TITLE_INSET,
                        (title_height - label.height()) / 2.0,
                        (width - actions_width - TITLE_INSET).max(0.0),
                        label.height(),
                    )?
                }
                action @ ("info" | "options") => {
                    let mut x = width - ACTION_INSET - control_height;
                    if action == "info" {
                        x -= control_height + ACTION_GAP;
                    }
                    Rect::new(
                        x,
                        (title_height - control_height) / 2.0,
                        control_height,
                        control_height,
                    )?
                }
                "content" => Rect::new(
                    left + CONTENT_INSET,
                    title_height + CONTENT_INSET,
                    (width - left - right - 2.0 * CONTENT_INSET).max(0.0),
                    (height - title_height - FOOTER_HEIGHT - 2.0 * CONTENT_INSET).max(0.0),
                )?,
                heading @ ("rail-in" | "rail-out") => {
                    let label = cx.measure(index, Constraints::default())?;
                    let x = if heading == "rail-in" {
                        6.0
                    } else {
                        width - 6.0 - label.width()
                    };
                    Rect::new(x, title_height + 5.0, label.width(), label.height())?
                }
                "footer" => Rect::new(
                    CONTENT_INSET,
                    height - FOOTER_HEIGHT + 4.0,
                    (width - 2.0 * CONTENT_INSET).max(0.0),
                    FOOTER_HEIGHT - 8.0,
                )?,
                key => {
                    let (port, label) = self.port(key).ok_or(RuntimeError::Unmounted)?;
                    let anchor = ports::socket(size, &self.ports, port, title_height)?;
                    if label {
                        let label = cx.measure(index, Constraints::default())?;
                        let x = match port.direction {
                            PortDirection::Input => anchor.x() + LABEL_GAP,
                            PortDirection::Output => anchor.x() - LABEL_GAP - label.width(),
                        };
                        Rect::new(
                            x,
                            anchor.y() - label.height() / 2.0,
                            label.width(),
                            label.height(),
                        )?
                    } else {
                        let reach = SOCKET_REACH;
                        Rect::new(
                            anchor.x() - reach,
                            anchor.y() - reach,
                            2.0 * reach,
                            2.0 * reach,
                        )?
                    }
                }
            };
            cx.place(index, rect)?;
        }
        Ok(())
    }
}
