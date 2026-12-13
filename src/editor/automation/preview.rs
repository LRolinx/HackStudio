use super::*;
use crate::kmauto::{
    execution::{ImageChain, ImageSourceRef, RunIndex},
    vision,
};
use gpui::StyledImage;
use std::time::{Duration, Instant, SystemTime};

type Slot = (u64, &'static str);
type Frame = Result<Arc<RenderImage>, String>;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Request {
    chain: ImageChain,
    modified: Option<SystemTime>,
}

impl Request {
    fn live(&self) -> bool {
        matches!(self.chain.source, ImageSourceRef::Screen)
    }

    fn render(&self, screen: Option<&Result<image::RgbaImage, String>>) -> Frame {
        let ops = &self.chain.operations;
        match &self.chain.source {
            ImageSourceRef::Screen => {
                let frame = screen.ok_or("等待截图")?.as_ref().map_err(Clone::clone)?;
                if ops.is_empty() {
                    vision::screen_preview_render_image(frame.clone(), 512)
                } else {
                    vision::preprocessed_screen_preview_render_image(frame, 512, ops)
                }
            }
            ImageSourceRef::File(path) => {
                let source = image::open(path).map_err(|_| "无法读取图片".to_owned())?;
                let output = if ops.is_empty() {
                    source
                } else {
                    image::DynamicImage::ImageLuma8(vision::preprocess_image(
                        source.into_luma8(),
                        ops,
                    ))
                };
                let output = if output.width().max(output.height()) > 512 {
                    output.thumbnail(512, 512)
                } else {
                    output
                };
                vision::screen_preview_render_image(output.into_rgba8(), 512)
            }
        }
    }
}

#[derive(Default)]
pub(in crate::editor) struct Previews {
    slots: HashMap<Slot, Request>,
    errors: HashMap<Slot, String>,
    frames: HashMap<Request, Frame>,
    busy: bool,
    next_capture: Option<Instant>,
}

impl Previews {
    pub(in crate::editor) fn update(
        &mut self,
        graph: &Graph,
        visible: impl Iterator<Item = u64>,
        cx: &mut Context<Editor>,
    ) {
        self.slots.clear();
        self.errors.clear();
        let mut visible = visible.peekable();
        if visible.peek().is_some()
            && let Some(projected) = graph.kmauto_graph()
        {
            let index = RunIndex::build(&projected);
            for id in visible {
                self.request(&index, (id, "image"));
                if matches!(graph.node(id).map(|n| &n.kind), Some(NodeKind::KMAuto(kind)) if matches!(**kind, Kind::FindImage { .. }))
                {
                    self.request(&index, (id, "scene"));
                }
            }
        }
        let wanted = self.slots.values().cloned().collect::<HashSet<_>>();
        self.frames.retain(|key, frame| {
            if wanted.contains(key) {
                return true;
            }
            if let Ok(image) = frame {
                cx.drop_image(image.clone(), None);
            }
            false
        });
        if self.busy {
            return;
        }
        let due = self.next_capture.is_none_or(|at| Instant::now() >= at);
        let jobs = wanted
            .into_iter()
            .filter(|key| !self.frames.contains_key(key) || (key.live() && due))
            .collect::<Vec<_>>();
        if jobs.is_empty() {
            return;
        }
        self.busy = true;
        let live = jobs.iter().any(Request::live);
        cx.spawn(async move |this, cx| {
            let frames = cx
                .background_executor()
                .spawn(async move {
                    let screen = live.then(vision::capture_first_screen);
                    jobs.into_iter()
                        .map(|job| {
                            let frame = job.render(screen.as_ref());
                            (job, frame)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let cache = &mut this.automation_previews;
                cache.busy = false;
                for (key, frame) in frames {
                    if cache.slots.values().any(|wanted| *wanted == key)
                        && let Some(Ok(old)) = cache.frames.insert(key, frame)
                    {
                        cx.drop_image(old, None);
                    }
                }
                if live {
                    cache.next_capture = Some(Instant::now() + Duration::from_millis(180));
                }
                cx.notify();
            });
            if live {
                cx.background_executor()
                    .timer(Duration::from_millis(185))
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    fn request(&mut self, index: &RunIndex<'_>, slot: Slot) {
        match index.preview_chain(slot.0, slot.1) {
            Ok(Some(chain)) => {
                let modified = match &chain.source {
                    ImageSourceRef::File(path) if path.trim().is_empty() => return,
                    ImageSourceRef::File(path) => {
                        fs::metadata(path).and_then(|m| m.modified()).ok()
                    }
                    ImageSourceRef::Screen => None,
                };
                self.slots.insert(slot, Request { chain, modified });
            }
            Ok(None) => {}
            Err(error) => {
                self.errors.insert(slot, error);
            }
        }
    }

    pub(super) fn source_label(&self, id: u64, port: &'static str) -> Option<String> {
        match &self.slots.get(&(id, port))?.chain.source {
            ImageSourceRef::File(path) => std::path::Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            ImageSourceRef::Screen => Some("实时屏幕".into()),
        }
    }

    pub(super) fn view(
        &self,
        id: u64,
        port: &'static str,
        empty: &str,
        height: f32,
        zoom: f32,
    ) -> AnyElement {
        let slot = (id, port);
        let request = self.slots.get(&slot);
        let frame = request.and_then(|key| self.frames.get(key));
        let mut panel = div()
            .w_full()
            .h(px(height * zoom))
            .flex_none()
            .rounded(px(5.))
            .overflow_hidden()
            .bg(rgb(COLOR_BG))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px((11. * zoom).max(7.)))
            .text_color(rgb(COLOR_MUTED));
        panel = match frame {
            Some(Ok(image)) => panel.child(
                img(image.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain),
            ),
            Some(Err(error)) => panel.text_color(rgb(COLOR_ERROR)).child(error.clone()),
            None => panel.child(self.errors.get(&slot).cloned().unwrap_or_else(|| {
                if request.is_some() {
                    "加载中".to_owned()
                } else {
                    empty.to_owned()
                }
            })),
        };
        panel.into_any_element()
    }
}
