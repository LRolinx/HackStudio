use crate::kmauto::model::{
    FlipMode, ImageConvolveKernel, ImageShape, ImageShapeKind, ImageStroke, MorphMode,
};
use gpui::RenderImage;
use image::{Frame, GrayImage, Luma, RgbaImage, imageops::FilterType};
use smallvec::SmallVec;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use xcap::Monitor;

/// 图像预处理操作（OpenCV 风格）。
///
/// 所有操作都在 `GrayImage`（8 位单通道）上执行，按 `preprocessors` 数组顺序依次应用：
/// - 每个操作都接受边界/退化输入（0×0、1×1、奇异参数）且不会 panic；
/// - 越界采样一律使用边界复制（replicate），与 OpenCV 的 `BORDER_REPLICATE` 一致；
/// - `Resize` 的尺寸参数为 0 或与原图相同时原样返回；
/// - `Rotate` 只支持 90/180/270 度（顺时针），其他角度为文档化的 no-op；
/// - `Convolve` 的核文本无法解析成 9 个有限浮点数时为文档化 no-op（恒等）；
///   9 个系数按行优先排列（k0 k1 k2 / k3 k4 k5 / k6 k7 k8），
///   卷积结果四舍五入后 clamp 到 0–255，**不做归一化**（核之和没有特殊含义，
///   需要归一化请在核文本里自己除好）。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ImagePreprocess {
    Grayscale,
    Threshold(u8),
    Blur(u8),
    Edges(u8),
    Contrast(i16),
    ManualEdit {
        crop_left: u16,
        crop_top: u16,
        crop_right: u16,
        crop_bottom: u16,
        brush_size: u8,
        paint_color: u32,
        strokes: Vec<ImageStroke>,
        shapes: Vec<ImageShape>,
    },
    /// 双线性（Triangle）缩放到 `width`×`height` 像素。
    Resize {
        width: u32,
        height: u32,
    },
    /// 水平 / 垂直 / 双向翻转。
    Flip {
        mode: FlipMode,
    },
    /// 顺时针旋转 90/180/270 度；其他角度为 no-op。
    Rotate {
        degrees: u16,
    },
    /// 反相：`v -> 255 - v`。
    Invert,
    /// 中值滤波，半径 `1..=7`，窗口 `(2r+1)×(2r+1)`。
    MedianBlur {
        radius: u8,
    },
    /// 灰度膨胀（窗口最大值），半径 `1..=7`。
    Dilate {
        radius: u8,
    },
    /// 灰度腐蚀（窗口最小值），半径 `1..=7`。
    Erode {
        radius: u8,
    },
    /// 非锐化掩模锐化，强度 `amount`（`0..=100`，0 为 no-op）。
    Sharpen {
        amount: u8,
    },
    /// 直方图均衡化。
    Equalize,
    /// 亮度增量（负数为压暗），结果 clamp 到 0–255。
    Brightness {
        delta: i16,
    },
    /// 3×3 自定义卷积（9 个逗号分隔浮点数，行优先，不归一化）。
    Convolve {
        kernel: String,
    },
    /// 自适应均值阈值：局部窗口均值减 `c`，大于阈值取 255，否则 0。
    AdaptiveThreshold {
        block_size: u8,
        c: i16,
    },
    /// 形态学开/闭运算：开=先腐蚀后膨胀，闭=先膨胀后腐蚀。
    Morphology {
        mode: MorphMode,
        radius: u8,
    },
}

/// 屏幕画面输入：一张已灰度化并预处理的场景图 + 它在虚拟桌面上的左上角坐标。
///
/// `origin` 用于把场景图内的局部匹配坐标换算成绝对屏幕坐标，这样“画面输入”
/// 流程（先截一次屏、多个识图节点复用同一张画面）与直接截屏识图的结果一致。
#[derive(Clone, Debug)]
pub struct GrayScene {
    pub image: GrayImage,
    pub origin: (i32, i32),
}

#[derive(Clone, Copy, Debug)]
pub struct ImageMatch {
    pub x: i32,
    pub y: i32,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub score: f32,
}

/// 抓取第一块显示器的一帧 RGBA 画面。
pub fn capture_first_screen() -> Result<RgbaImage, String> {
    let monitor = Monitor::all()
        .map_err(|error| format!("无法读取显示器列表：{error}"))?
        .into_iter()
        .next()
        .ok_or_else(|| "没有可用的显示器".to_owned())?;
    monitor
        .capture_image()
        .map_err(|error| format!("屏幕截图失败：{error}"))
}

/// 把屏幕帧保存为 PNG。仅在图像编辑、保存图像等需要文件路径的功能中调用。
pub fn save_screen_preview_frame(screenshot: &RgbaImage) -> Result<std::path::PathBuf, String> {
    let directory = std::env::temp_dir().join("kmauto-screen-view");
    std::fs::create_dir_all(&directory).map_err(|error| format!("无法保存屏幕画面：{error}"))?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = directory.join(format!("screen-{timestamp}.png"));
    screenshot
        .save_with_format(&path, image::ImageFormat::Png)
        .map_err(|error| format!("无法保存屏幕画面：{error}"))?;
    Ok(path)
}

pub fn capture_screen_preview() -> Result<std::path::PathBuf, String> {
    let screenshot = capture_first_screen()?;
    save_screen_preview_frame(&screenshot)
}

/// 将 RGBA 屏幕帧缩放后转换为 GPUI 可直接渲染的 BGRA 图像，避免预览频繁写盘。
pub fn screen_preview_render_image(
    screenshot: RgbaImage,
    max_dimension: u32,
) -> Result<Arc<RenderImage>, String> {
    rgba_screen_to_render_image(resize_screen_frame(&screenshot, max_dimension)?)
}

/// 对实时屏幕缩略帧应用图像预处理，再转换为 GPUI 渲染图。
pub fn preprocessed_screen_preview_render_image(
    screenshot: &RgbaImage,
    max_dimension: u32,
    operations: &[ImagePreprocess],
) -> Result<Arc<RenderImage>, String> {
    let preview = resize_screen_frame(screenshot, max_dimension)?;
    let gray = preprocess_image(image::imageops::grayscale(&preview), operations);
    if gray.width() == 0 || gray.height() == 0 {
        return Err("预处理后的屏幕预览为空".to_owned());
    }
    let rgba = RgbaImage::from_fn(gray.width(), gray.height(), |x, y| {
        let value = gray.get_pixel(x, y).0[0];
        image::Rgba([value, value, value, 255])
    });
    rgba_screen_to_render_image(rgba)
}

fn resize_screen_frame(screenshot: &RgbaImage, max_dimension: u32) -> Result<RgbaImage, String> {
    if screenshot.width() == 0 || screenshot.height() == 0 {
        return Err("屏幕截图为空".to_owned());
    }
    let max_dimension = max_dimension.max(1);
    if screenshot.width().max(screenshot.height()) > max_dimension {
        let scale = max_dimension as f32 / screenshot.width().max(screenshot.height()) as f32;
        Ok(image::imageops::resize(
            screenshot,
            (screenshot.width() as f32 * scale).round().max(1.0) as u32,
            (screenshot.height() as f32 * scale).round().max(1.0) as u32,
            FilterType::Triangle,
        ))
    } else {
        Ok(screenshot.clone())
    }
}

fn rgba_screen_to_render_image(mut screenshot: RgbaImage) -> Result<Arc<RenderImage>, String> {
    if screenshot.width() == 0 || screenshot.height() == 0 {
        return Err("屏幕截图为空".to_owned());
    }
    // GPUI 的 RenderImage 使用 BGRA 排列。
    for pixel in screenshot.as_mut().chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new(SmallVec::from_elem(
        Frame::new(screenshot),
        1,
    ))))
}

pub fn write_preprocessed_preview(
    source_path: &str,
    preprocessors: &[ImagePreprocess],
    output_path: &Path,
) -> Result<(), String> {
    let source = image::open(Path::new(source_path))
        .map_err(|error| format!("无法读取预览图片：{error}"))?
        .to_luma8();
    if source.width() == 0 || source.height() == 0 {
        return Err("预览图片为空".to_owned());
    }
    let processed = preprocess_image(source, preprocessors);
    let max_dimension = processed.width().max(processed.height());
    let preview = if max_dimension > 768 {
        let scale = 768.0 / max_dimension as f32;
        image::imageops::resize(
            &processed,
            ((processed.width() as f32 * scale).round() as u32).max(1),
            ((processed.height() as f32 * scale).round() as u32).max(1),
            FilterType::Triangle,
        )
    } else {
        processed
    };
    preview
        .save_with_format(output_path, image::ImageFormat::Png)
        .map_err(|error| format!("无法保存预处理预览：{error}"))
}

/// 采集虚拟桌面坐标 (x, y) 处的屏幕像素颜色。
pub fn sample_screen_pixel(x: i32, y: i32) -> Result<(u8, u8, u8), String> {
    let monitors = Monitor::all().map_err(|error| format!("无法读取显示器列表：{error}"))?;
    for monitor in monitors {
        let origin_x = monitor
            .x()
            .map_err(|error| format!("无法读取显示器位置：{error}"))?;
        let origin_y = monitor
            .y()
            .map_err(|error| format!("无法读取显示器位置：{error}"))?;
        let width = monitor
            .width()
            .map_err(|error| format!("无法读取显示器尺寸：{error}"))?;
        let height = monitor
            .height()
            .map_err(|error| format!("无法读取显示器尺寸：{error}"))?;
        let right = origin_x.saturating_add(i32::try_from(width).unwrap_or(i32::MAX));
        let bottom = origin_y.saturating_add(i32::try_from(height).unwrap_or(i32::MAX));
        if x < origin_x || y < origin_y || x >= right || y >= bottom {
            continue;
        }
        let local_x = (x - origin_x) as u32;
        let local_y = (y - origin_y) as u32;
        let screenshot = monitor
            .capture_image()
            .map_err(|error| format!("屏幕截图失败：{error}"))?;
        if local_x >= screenshot.width() || local_y >= screenshot.height() {
            return Err(format!("坐标 ({x}, {y}) 超出屏幕截图范围"));
        }
        let pixel = screenshot.get_pixel(local_x, local_y);
        return Ok((pixel[0], pixel[1], pixel[2]));
    }
    Err(format!("坐标 ({x}, {y}) 不在任何显示器范围内"))
}

/// 载入图像、应用预处理链后保存为 PNG；自动创建输出目录。
pub fn save_processed_image(
    source_path: &str,
    preprocessors: &[ImagePreprocess],
    output: &Path,
) -> Result<(), String> {
    if source_path.trim().is_empty() {
        return Err("图像来源为空".to_owned());
    }
    let source = image::open(Path::new(source_path))
        .map_err(|error| format!("无法读取图像：{error}"))?
        .to_luma8();
    if source.width() == 0 || source.height() == 0 {
        return Err("图像为空".to_owned());
    }
    let processed = preprocess_image(source, preprocessors);
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|error| format!("无法创建保存目录：{error}"))?;
    }
    processed
        .save_with_format(output, image::ImageFormat::Png)
        .map_err(|error| format!("无法保存图像：{error}"))
}

/// 载入图片文件，转灰度并按顺序应用预处理链。
///
/// 错误：路径为空、文件无法解码/读取、预处理后为空图。
pub fn load_preprocessed_image(
    path: &str,
    operations: &[ImagePreprocess],
) -> Result<GrayImage, String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("图像来源为空".to_owned());
    }
    let source = image::open(Path::new(path))
        .map_err(|error| format!("无法读取图像：{error}"))?
        .to_luma8();
    let processed = preprocess_image(source, operations);
    if processed.width() == 0 || processed.height() == 0 {
        return Err("图像为空".to_owned());
    }
    Ok(processed)
}

/// 截取第一台显示器画面，灰度化并按顺序应用预处理链。
///
/// 返回的 `GrayScene.origin` 是该显示器的虚拟桌面左上角坐标；匹配结果用它
/// 换算成绝对屏幕坐标。错误：显示器列表/截图失败、预处理后为空图。
pub fn capture_preprocessed_screen(operations: &[ImagePreprocess]) -> Result<GrayScene, String> {
    let monitor = Monitor::all()
        .map_err(|error| format!("无法读取显示器列表：{error}"))?
        .into_iter()
        .next()
        .ok_or_else(|| "没有可用的显示器".to_owned())?;
    let origin_x = monitor
        .x()
        .map_err(|error| format!("无法读取显示器位置：{error}"))?;
    let origin_y = monitor
        .y()
        .map_err(|error| format!("无法读取显示器位置：{error}"))?;
    let screenshot = monitor
        .capture_image()
        .map_err(|error| format!("屏幕截图失败：{error}"))?;
    let screen = preprocess_image(image::imageops::grayscale(&screenshot), operations);
    if screen.width() == 0 || screen.height() == 0 {
        return Err("屏幕截图为空".to_owned());
    }
    Ok(GrayScene {
        image: screen,
        origin: (origin_x, origin_y),
    })
}

/// 在“画面输入”场景或实时屏幕中查找模板图片。
///
/// - `scene = Some`：只在 `scene.image` 中匹配，结果按 `scene.origin` 平移到
///   绝对屏幕坐标（`x/y/left/top/right/bottom` 全部是绝对坐标）；
/// - `scene = None`：保留旧行为——逐个截取所有显示器，用
///   `fallback_screen_operations` 预处理屏幕，取分数最高的匹配（绝对坐标）。
///
/// 模板图片总是先转灰度再应用 `template_operations`。模板为空/无法读取时返回错误；
/// 没有匹配返回 `Ok(None)`。
pub fn find_image_in_scene(
    template_path: &str,
    template_operations: &[ImagePreprocess],
    scene: Option<&GrayScene>,
    fallback_screen_operations: &[ImagePreprocess],
) -> Result<Option<ImageMatch>, String> {
    let template_path = template_path.trim();
    if template_path.is_empty() {
        return Err("请先为识图节点选择模板图片".to_owned());
    }
    let template = image::open(Path::new(template_path))
        .map_err(|error| format!("无法读取模板图片：{error}"))?
        .to_luma8();
    let template = preprocess_image(template, template_operations);
    if template.width() == 0 || template.height() == 0 {
        return Err("模板图片为空".to_owned());
    }
    find_prepared_image_in_scene(&template, scene, fallback_screen_operations)
}

/// 使用已载入并预处理过的模板匹配当前场景。
///
/// 执行器在一次运行中复用模板，避免重复循环识图时每轮重新解码图片；
/// 画面仍然每轮重新抓取和处理。
pub fn find_prepared_image_in_scene(
    template: &GrayImage,
    scene: Option<&GrayScene>,
    fallback_screen_operations: &[ImagePreprocess],
) -> Result<Option<ImageMatch>, String> {
    if template.width() == 0 || template.height() == 0 {
        return Err("模板图片为空".to_owned());
    }
    if let Some(scene) = scene {
        let Some((x, y, score)) = match_gray_template(&scene.image, template) else {
            return Ok(None);
        };
        return Ok(Some(absolute_match(scene.origin, template, x, y, score)));
    }

    let monitors = Monitor::all().map_err(|error| format!("无法读取显示器列表：{error}"))?;
    let mut best: Option<ImageMatch> = None;
    for monitor in monitors {
        let origin_x = monitor
            .x()
            .map_err(|error| format!("无法读取显示器位置：{error}"))?;
        let origin_y = monitor
            .y()
            .map_err(|error| format!("无法读取显示器位置：{error}"))?;
        let screenshot = monitor
            .capture_image()
            .map_err(|error| format!("屏幕截图失败：{error}"))?;
        let screen = preprocess_image(
            image::imageops::grayscale(&screenshot),
            fallback_screen_operations,
        );
        let Some((x, y, score)) = match_gray_template(&screen, template) else {
            continue;
        };
        let found = absolute_match((origin_x, origin_y), template, x, y, score);
        if best.is_none_or(|best| found.score > best.score) {
            best = Some(found);
        }
    }
    Ok(best)
}

/// 旧版识图入口（保留公开 API 与行为）：模板与屏幕使用同一条预处理链。
///
/// 等价于 `find_image_in_scene(template_path, preprocessors, None, preprocessors)`。
/// 目前执行器走 `find_image_in_scene`，此函数保留给旧调用方与单元测试。
#[allow(dead_code)]
pub fn find_image(
    template_path: &str,
    preprocessors: &[ImagePreprocess],
) -> Result<Option<ImageMatch>, String> {
    find_image_in_scene(template_path, preprocessors, None, preprocessors)
}

/// 把场景图（或显示器）内的局部匹配坐标换算成带中心点的绝对坐标 `ImageMatch`。
fn absolute_match(
    origin: (i32, i32),
    template: &GrayImage,
    x: i32,
    y: i32,
    score: f32,
) -> ImageMatch {
    let left = origin.0.saturating_add(x);
    let top = origin.1.saturating_add(y);
    ImageMatch {
        x: left.saturating_add(template.width() as i32 / 2),
        y: top.saturating_add(template.height() as i32 / 2),
        left,
        top,
        right: left.saturating_add(template.width() as i32),
        bottom: top.saturating_add(template.height() as i32),
        score,
    }
}

/// 在已灰度化（并已预处理）的屏幕/场景图中查找模板，返回局部坐标与相似度。
fn match_gray_template(screen: &GrayImage, template: &GrayImage) -> Option<(i32, i32, f32)> {
    if template.width() == 0
        || template.height() == 0
        || screen.width() == 0
        || screen.height() == 0
    {
        return None;
    }
    if template.width() > screen.width() || template.height() > screen.height() {
        return None;
    }

    let gray = template.as_raw()[0];
    if template.as_raw().iter().all(|&value| value == gray) {
        // 纯色没有可用于相关性计算的方差，只接受完整相同的矩形。
        let mut heights = vec![0u32; screen.width() as usize];
        for (y, row) in screen.rows().enumerate() {
            let mut run = 0;
            for (x, (height, pixel)) in heights.iter_mut().zip(row).enumerate() {
                *height = if pixel[0] == gray { *height + 1 } else { 0 };
                run = if *height >= template.height() {
                    run + 1
                } else {
                    0
                };
                if run == template.width() {
                    return Some((
                        (x as u32 + 1 - run) as i32,
                        (y as u32 + 1 - template.height()) as i32,
                        1.0,
                    ));
                }
            }
        }
        return None;
    }
    let screen_area = u64::from(screen.width()) * u64::from(screen.height());
    let template_area = u64::from(template.width()) * u64::from(template.height());
    // 小模板缩放后可能丢失全部纹理。按实际候选数估算原尺寸匹配成本。
    let candidates = u64::from(screen.width() - template.width() + 1)
        * u64::from(screen.height() - template.height() + 1);
    if candidates <= 60_000_000 / template_area || template_area <= 16 {
        return best_match(screen, template).map(|(x, y, score)| (x as i32, y as i32, score));
    }
    let scale_for_template = ((template_area as f64 / 1200.0).sqrt().ceil() as u32).max(1);
    let operations = (screen_area as f64 * template_area as f64 / 60_000_000.0)
        .sqrt()
        .sqrt()
        .ceil() as u32;
    let scale = scale_for_template.max(operations).max(2).min(64);
    let coarse_screen = resize_gray(screen, scale);
    let coarse_template = resize_gray(template, scale);
    let (coarse_x, coarse_y, _) = best_match(&coarse_screen, &coarse_template)?;

    let scale_x = screen.width() as f32 / coarse_screen.width() as f32;
    let scale_y = screen.height() as f32 / coarse_screen.height() as f32;
    let predicted_x = (coarse_x as f32 * scale_x).round() as u32;
    let predicted_y = (coarse_y as f32 * scale_y).round() as u32;

    let refine_scale = if scale > 3 { (scale / 3).max(2) } else { 1 };
    let search_radius = scale.saturating_mul(2);
    let search_region =
        crop_search_region(&screen, template, predicted_x, predicted_y, search_radius);
    let Some((region_x, region_y, region)) = search_region else {
        return None;
    };

    let (refined_x, refined_y, _) = if refine_scale > 1 {
        let small_region = resize_gray(&region, refine_scale);
        let small_template = resize_gray(template, refine_scale);
        let (x, y, _) = best_match(&small_region, &small_template)?;
        let sx = region.width() as f32 / small_region.width() as f32;
        let sy = region.height() as f32 / small_region.height() as f32;
        (
            region_x + (x as f32 * sx).round() as u32,
            region_y + (y as f32 * sy).round() as u32,
            0.0,
        )
    } else {
        let (x, y, score) = best_match(&region, template)?;
        (region_x + x, region_y + y, score)
    };

    let max_candidates = (40_000_000 / template_area.max(1)).max(1);
    let max_radius = ((max_candidates as f64).sqrt() - 1.0)
        .max(0.0)
        .mul_add(0.5, 0.0) as u32;
    let final_radius = if refine_scale > 1 {
        (refine_scale.saturating_mul(2)).min(max_radius)
    } else {
        0
    };
    let final_region = crop_search_region(&screen, template, refined_x, refined_y, final_radius)?;
    let (local_x, local_y, score) = best_match(&final_region.2, template)?;
    let x = final_region.0 + local_x;
    let y = final_region.1 + local_y;
    Some((x as i32, y as i32, score))
}

pub(crate) fn preprocess_image(
    mut image: GrayImage,
    preprocessors: &[ImagePreprocess],
) -> GrayImage {
    for operation in preprocessors {
        image = match operation {
            ImagePreprocess::Grayscale => image,
            ImagePreprocess::Threshold(level) => {
                for pixel in image.pixels_mut() {
                    pixel.0[0] = if pixel.0[0] >= *level { 255 } else { 0 };
                }
                image
            }
            ImagePreprocess::Blur(radius) => image::imageops::blur(&image, f32::from(*radius)),
            ImagePreprocess::Edges(threshold) => sobel_edges(&image, *threshold),
            ImagePreprocess::Contrast(amount) => {
                image::imageops::contrast(&image, f32::from(*amount))
            }
            ImagePreprocess::ManualEdit {
                crop_left,
                crop_top,
                crop_right,
                crop_bottom,
                brush_size,
                paint_color,
                strokes,
                shapes,
            } => edit_image(
                image,
                *crop_left,
                *crop_top,
                *crop_right,
                *crop_bottom,
                *brush_size,
                *paint_color,
                strokes,
                shapes,
            ),
            ImagePreprocess::Resize { width, height } => resize_gray_to(&image, *width, *height),
            ImagePreprocess::Flip { mode } => flip_gray(&image, *mode),
            ImagePreprocess::Rotate { degrees } => rotate_gray(&image, *degrees),
            ImagePreprocess::Invert => invert_gray(&image),
            ImagePreprocess::MedianBlur { radius } => median_blur_gray(&image, *radius),
            ImagePreprocess::Dilate { radius } => {
                morphology_gray(&image, *radius, Morphology::Dilate)
            }
            ImagePreprocess::Erode { radius } => {
                morphology_gray(&image, *radius, Morphology::Erode)
            }
            ImagePreprocess::Sharpen { amount } => sharpen_gray(&image, *amount),
            ImagePreprocess::Equalize => equalize_gray(&image),
            ImagePreprocess::Brightness { delta } => brightness_gray(&image, *delta),
            ImagePreprocess::Convolve { kernel } => convolve_gray(&image, kernel),
            ImagePreprocess::AdaptiveThreshold { block_size, c } => {
                adaptive_threshold_gray(&image, *block_size, *c)
            }
            ImagePreprocess::Morphology { mode, radius } => {
                morphology_open_close_gray(&image, *mode, *radius)
            }
        };
    }
    image
}

/// 图像是否为空（0 宽或 0 高）。所有新算子先过这道检查再做 `imageops` 调用，
/// 避免第三方库在退化输入上 panic。

/// 自适应均值阈值：用积分图计算 `(2r+1)²` 局部窗口均值，阈值 = 均值 - c。
/// 块大小限制为 3..=51 的奇数；退化输入原样返回。复杂度 O(W×H)。
fn adaptive_threshold_gray(image: &GrayImage, block_size: u8, c: i16) -> GrayImage {
    if is_empty_image(image) {
        return image.clone();
    }
    let width = image.width() as usize;
    let height = image.height() as usize;
    let block = (block_size.max(3).min(51) | 1) as usize;
    let radius = block / 2;
    let mut integral = vec![0u64; (width + 1) * (height + 1)];
    for y in 0..height {
        let mut row_sum = 0u64;
        for x in 0..width {
            row_sum += u64::from(image.get_pixel(x as u32, y as u32).0[0]);
            integral[(y + 1) * (width + 1) + x + 1] = integral[y * (width + 1) + x + 1] + row_sum;
        }
    }
    let window_sum = |left: usize, top: usize, right: usize, bottom: usize| -> u64 {
        let right = right.min(width);
        let bottom = bottom.min(height);
        if left >= right || top >= bottom {
            return 0;
        }
        integral[bottom * (width + 1) + right] + integral[top * (width + 1) + left]
            - integral[top * (width + 1) + right]
            - integral[bottom * (width + 1) + left]
    };
    GrayImage::from_fn(image.width(), image.height(), |x, y| {
        let x = x as usize;
        let y = y as usize;
        let left = x.saturating_sub(radius);
        let top = y.saturating_sub(radius);
        let right = (x + radius + 1).min(width);
        let bottom = (y + radius + 1).min(height);
        let count = ((right - left) * (bottom - top)).max(1) as u64;
        let mean = (window_sum(left, top, right, bottom) / count) as i64;
        let threshold = mean - i64::from(c);
        let value = i64::from(image.get_pixel(x as u32, y as u32).0[0]);
        Luma([if value > threshold { 255 } else { 0 }])
    })
}

/// 形态学开/闭运算：先腐蚀后膨胀为开（去小噪点），先膨胀后腐蚀为闭（填小孔洞）。
fn morphology_open_close_gray(image: &GrayImage, mode: MorphMode, radius: u8) -> GrayImage {
    if is_empty_image(image) {
        return image.clone();
    }
    match mode {
        MorphMode::Open => {
            let eroded = morphology_gray(image, radius, Morphology::Erode);
            morphology_gray(&eroded, radius, Morphology::Dilate)
        }
        MorphMode::Close => {
            let dilated = morphology_gray(image, radius, Morphology::Dilate);
            morphology_gray(&dilated, radius, Morphology::Erode)
        }
    }
}

fn is_empty_image(image: &GrayImage) -> bool {
    image.width() == 0 || image.height() == 0
}

/// 缩放到指定尺寸（Triangle/双线性）。尺寸相同、任一维为 0 或原图为空时原样返回。
///
/// 复杂度：`imageops::resize` 对每个输出像素做常数次采样，O(W_out×H_out)。
fn resize_gray_to(image: &GrayImage, width: u32, height: u32) -> GrayImage {
    if width == 0 || height == 0 || is_empty_image(image) {
        return image.clone();
    }
    if image.width() == width && image.height() == height {
        return image.clone();
    }
    image::imageops::resize(image, width, height, FilterType::Triangle)
}

/// 翻转：Horizontal=左右、Vertical=上下、Both=先水平后垂直。
///
/// 复杂度 O(W×H)，无额外缓冲以外的分配。
fn flip_gray(image: &GrayImage, mode: FlipMode) -> GrayImage {
    if is_empty_image(image) {
        return image.clone();
    }
    match mode {
        FlipMode::Horizontal => image::imageops::flip_horizontal(image),
        FlipMode::Vertical => image::imageops::flip_vertical(image),
        FlipMode::Both => image::imageops::flip_vertical(&image::imageops::flip_horizontal(image)),
    }
}

/// 顺时针旋转 90/180/270 度；其他角度原样返回（文档化 no-op，不 panic）。
///
/// 复杂度 O(W×H)；90/270 度会交换宽高。
fn rotate_gray(image: &GrayImage, degrees: u16) -> GrayImage {
    if is_empty_image(image) {
        return image.clone();
    }
    match degrees {
        90 => image::imageops::rotate90(image),
        180 => image::imageops::rotate180(image),
        270 => image::imageops::rotate270(image),
        _ => image.clone(),
    }
}

/// 反相：`v -> 255 - v`。
fn invert_gray(image: &GrayImage) -> GrayImage {
    let mut inverted = image.clone();
    for pixel in inverted.pixels_mut() {
        pixel.0[0] = 255 - pixel.0[0];
    }
    inverted
}

/// 中值滤波（半径 1..=7，窗口 `(2r+1)×(2r+1)`，边界复制）。
///
/// 实现：每行维护一个 256 桶直方图和“小于当前中值的样本数”，窗口横向滑动时
/// 只移除旧列、加入新列（各 2r+1 个样本，O(r)），中值指针从上一次取值出发
/// 小步修正（平均 O(1)，最坏 O(256)）。没有逐像素分配。
///
/// 复杂度：约 O(W×H×(2r+1) + W×H×中值位移)，1080p 约几十毫秒、4K 约数百毫秒
/// （release，r=7 最慢）；空间 O(W×H) 输出 + 256×u32 常量。
fn median_blur_gray(image: &GrayImage, radius: u8) -> GrayImage {
    if is_empty_image(image) {
        return image.clone();
    }
    let width = image.width() as usize;
    let height = image.height() as usize;
    let radius = i32::from(radius.clamp(1, 7));
    let source = image.as_raw();
    let mut output = GrayImage::new(width as u32, height as u32);
    let target = output.as_mut();
    let window = ((2 * radius + 1) * (2 * radius + 1)) as u32;
    let rank = window / 2;
    for y in 0..height {
        let mut histogram = [0_u32; 256];
        // 初始窗口（x=0）用边界复制填充：越界样本取最近的边缘像素。
        for dy in -radius..=radius {
            let sample_y = (y as i32 + dy).clamp(0, height as i32 - 1) as usize;
            let row = sample_y * width;
            for dx in -radius..=radius {
                let sample_x = dx.clamp(0, width as i32 - 1) as usize;
                histogram[source[row + sample_x] as usize] += 1;
            }
        }
        let mut median = 0_u8;
        let mut below = 0_u32;
        while median < 255 && below + histogram[median as usize] <= rank {
            below += histogram[median as usize];
            median += 1;
        }
        for x in 0..width {
            if x > 0 {
                let remove_x = (x as i32 - 1 - radius).clamp(0, width as i32 - 1) as usize;
                let add_x = (x as i32 + radius).clamp(0, width as i32 - 1) as usize;
                for dy in -radius..=radius {
                    let sample_y = (y as i32 + dy).clamp(0, height as i32 - 1) as usize;
                    let row = sample_y * width;
                    let removed = source[row + remove_x] as usize;
                    histogram[removed] -= 1;
                    if removed < median as usize {
                        below -= 1;
                    }
                    let added = source[row + add_x] as usize;
                    histogram[added] += 1;
                    if added < median as usize {
                        below += 1;
                    }
                }
                while below > rank {
                    if median == 0 {
                        break;
                    }
                    median -= 1;
                    below -= histogram[median as usize];
                }
                while median < 255 && below + histogram[median as usize] <= rank {
                    below += histogram[median as usize];
                    median += 1;
                }
            }
            target[y * width + x] = median;
        }
    }
    output
}

/// 灰度形态学极值类型。
#[derive(Clone, Copy)]
enum Morphology {
    /// 膨胀：窗口最大值。
    Dilate,
    /// 腐蚀：窗口最小值。
    Erode,
}

/// 灰度膨胀/腐蚀（半径 1..=7，边界复制）。
///
/// 实现：先对每行做水平 `(2r+1)` 窗口极值，再对结果做垂直窗口极值——
/// 可分离滤波，复杂度 O(W×H×(2r+1))，而不是逐像素 O(r²) 的 2D 窗口；
/// 空间只需一张中间图。
fn morphology_gray(image: &GrayImage, radius: u8, kind: Morphology) -> GrayImage {
    if is_empty_image(image) {
        return image.clone();
    }
    let width = image.width();
    let height = image.height();
    let radius = u32::from(radius.clamp(1, 7));
    let mut horizontal = GrayImage::new(width, height);
    for y in 0..height {
        let row = (y * width) as usize;
        for x in 0..width {
            let start = x.saturating_sub(radius);
            let end = (x + radius).min(width - 1);
            let mut value = image.as_raw()[row + start as usize];
            for sample_x in start + 1..=end {
                let sample = image.as_raw()[row + sample_x as usize];
                value = match kind {
                    Morphology::Dilate => value.max(sample),
                    Morphology::Erode => value.min(sample),
                };
            }
            horizontal.as_mut()[(y * width + x) as usize] = value;
        }
    }
    let mut output = GrayImage::new(width, height);
    for y in 0..height {
        let start = y.saturating_sub(radius);
        let end = (y + radius).min(height - 1);
        for x in 0..width {
            let mut value = horizontal.as_raw()[(start * width + x) as usize];
            for sample_y in start + 1..=end {
                let sample = horizontal.as_raw()[(sample_y * width + x) as usize];
                value = match kind {
                    Morphology::Dilate => value.max(sample),
                    Morphology::Erode => value.min(sample),
                };
            }
            output.as_mut()[(y * width + x) as usize] = value;
        }
    }
    output
}

/// 锐化：非锐化掩模（unsharp mask）。
///
/// `blurred = blur(image, sigma=1.5)`，`out = clamp(v + (amount/50) × (v - blurred))`。
/// `amount = 0` 为 no-op；`amount` 越大边缘对比越强（范围为模型校验的 1..=100）。
/// 复杂度 O(W×H) + 一次高斯模糊。
fn sharpen_gray(image: &GrayImage, amount: u8) -> GrayImage {
    if amount == 0 || is_empty_image(image) {
        return image.clone();
    }
    let strength = f32::from(amount) / 50.0;
    let blurred = image::imageops::blur(image, 1.5);
    GrayImage::from_fn(image.width(), image.height(), |x, y| {
        let original = f32::from(image.get_pixel(x, y).0[0]);
        let low = f32::from(blurred.get_pixel(x, y).0[0]);
        let value = (original + (original - low) * strength)
            .round()
            .clamp(0.0, 255.0) as u8;
        Luma([value])
    })
}

/// 直方图均衡化：`out = round((cdf(v) - cdf_min) / (N - cdf_min) × 255)`。
///
/// 只统计实际出现的灰度级（空桶不参与），映射后整体拉伸到 0–255；
/// 单值图像（`N == cdf_min`，分母为 0）原样返回。复杂度 O(W×H + 256)。
fn equalize_gray(image: &GrayImage) -> GrayImage {
    if is_empty_image(image) {
        return image.clone();
    }
    let total = u64::from(image.width()) * u64::from(image.height());
    let mut histogram = [0_u64; 256];
    for &value in image.as_raw() {
        histogram[value as usize] += 1;
    }
    let mut cumulative = [0_u64; 256];
    let mut running = 0_u64;
    for value in 0..256 {
        running += histogram[value];
        cumulative[value] = running;
    }
    let minimum = cumulative
        .iter()
        .copied()
        .find(|&count| count > 0)
        .unwrap_or(0);
    if total <= minimum {
        return image.clone();
    }
    let scale = 255.0 / (total - minimum) as f64;
    let mut lookup = [0_u8; 256];
    for value in 0..256 {
        lookup[value] = ((cumulative[value].saturating_sub(minimum) as f64) * scale)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    GrayImage::from_fn(image.width(), image.height(), |x, y| {
        Luma([lookup[image.get_pixel(x, y).0[0] as usize]])
    })
}

/// 亮度增量：`out = clamp(v + delta, 0, 255)`；`delta` 可为负（压暗）。
fn brightness_gray(image: &GrayImage, delta: i16) -> GrayImage {
    let delta = i32::from(delta);
    GrayImage::from_fn(image.width(), image.height(), |x, y| {
        let value = i32::from(image.get_pixel(x, y).0[0]) + delta;
        Luma([value.clamp(0, 255) as u8])
    })
}

/// 3×3 自定义卷积（边界复制，结果四舍五入后 clamp 到 0–255，**不归一化**）。
///
/// `kernel` 是 9 个逗号分隔的有限浮点数，行优先：`k0 k1 k2 / k3 k4 k5 / k6 k7 k8`
/// 对应模板位置 `(-1,-1)..=(1,1)`。解析失败（数量不是 9、含非数字/非有限值）时
/// 文档化 no-op（原图返回），与模型校验保持一致。复杂度 O(W×H×9)。
fn convolve_gray(image: &GrayImage, kernel: &str) -> GrayImage {
    let Some(kernel) = ImageConvolveKernel::parse_text(kernel) else {
        return image.clone();
    };
    if is_empty_image(image) {
        return image.clone();
    }
    let width = image.width() as i32;
    let height = image.height() as i32;
    GrayImage::from_fn(image.width(), image.height(), |x, y| {
        let x = x as i32;
        let y = y as i32;
        let mut sum = 0.0_f32;
        for (index, coefficient) in kernel.iter().enumerate() {
            let dx = index as i32 % 3 - 1;
            let dy = index as i32 / 3 - 1;
            let sample_x = (x + dx).clamp(0, width - 1) as u32;
            let sample_y = (y + dy).clamp(0, height - 1) as u32;
            sum += f32::from(image.get_pixel(sample_x, sample_y).0[0]) * coefficient;
        }
        Luma([sum.round().clamp(0.0, 255.0) as u8])
    })
}

/// 图形/笔刷允许的最大线宽（像素），与模型校验保持一致。
const MAX_STROKE_THICKNESS: u8 = 64;

/// 把 0xRRGGBB 颜色按 BT.709 亮度权重换算成灰度值。
fn paint_luma(color: u32) -> u8 {
    let red = ((color >> 16) & 0xff) as f32;
    let green = ((color >> 8) & 0xff) as f32;
    let blue = (color & 0xff) as f32;
    (0.2126 * red + 0.7152 * green + 0.0722 * blue)
        .round()
        .clamp(0.0, 255.0) as u8
}

/// 千分比坐标 (0–1000) 换算成像素索引；1000 对应最后一个像素。
///
/// 手工编辑的坐标表示“当前（裁剪前）整图”的千分比，所以绘制全部发生在整图上，
/// 裁剪只在最后执行——这与 UI 编辑器的叠加层坐标一致。
fn per_mille_to_pixel(value: u16, extent: u32) -> u32 {
    if extent <= 1 {
        return 0;
    }
    u32::from(value.min(1000)) * (extent - 1) / 1000
}

/// 统一的落笔目标：普通落笔写入颜色，擦除时从手工编辑前的原始像素恢复。
struct PaintSurface<'a> {
    image: &'a mut GrayImage,
    pristine: Option<&'a GrayImage>,
    value: u8,
    erase: bool,
}

impl<'a> PaintSurface<'a> {
    fn new(
        image: &'a mut GrayImage,
        pristine: Option<&'a GrayImage>,
        value: u8,
        erase: bool,
    ) -> Self {
        Self {
            image,
            pristine,
            value,
            erase,
        }
    }

    /// 写入单个像素；越界坐标直接忽略（图形可以超出图像，但不会画到外面）。
    fn put(&mut self, x: i64, y: i64) {
        if x < 0 || y < 0 {
            return;
        }
        let (x, y) = (x as u32, y as u32);
        if x >= self.image.width() || y >= self.image.height() {
            return;
        }
        let value = if self.erase {
            self.pristine.map_or(self.value, |p| p.get_pixel(x, y).0[0])
        } else {
            self.value
        };
        self.image.put_pixel(x, y, Luma([value]));
    }

    /// 圆形笔刷涂一个点，radius 单位为像素。
    ///
    /// 覆盖判据是像素中心到笔刷中心的距离 ≤ 半径，因此实际笔画宽度约为
    /// `2*floor(radius)+1` 像素：radius 0.5（线宽 1/2）为 1 像素宽，
    /// radius 4（线宽 8）为 9 像素宽。1 像素宽的细线会吸附到最近像素中心，
    /// 避免斜线因为浮点位置被涂成 2 像素宽。
    fn dab(&mut self, center_x: f32, center_y: f32, radius: f32) {
        if !center_x.is_finite() || !center_y.is_finite() {
            return;
        }
        let radius = if radius.is_finite() {
            radius.max(0.0)
        } else {
            return;
        };
        let (center_x, center_y) = if radius <= 0.5 {
            (center_x.round(), center_y.round())
        } else {
            (center_x, center_y)
        };
        let min_x = (center_x - radius).floor() as i64;
        let max_x = (center_x + radius).ceil() as i64;
        let min_y = (center_y - radius).floor() as i64;
        let max_y = (center_y + radius).ceil() as i64;
        let radius_squared = (radius * radius).max(0.25);
        for y in min_y..=max_y {
            let dy = y as f32 - center_y;
            for x in min_x..=max_x {
                let dx = x as f32 - center_x;
                if dx * dx + dy * dy <= radius_squared {
                    self.put(x, y);
                }
            }
        }
    }

    /// 沿线段连续落圆点；采样间距不超过笔刷半径，保证线身连续。
    fn line(&mut self, start: (f32, f32), end: (f32, f32), radius: f32) {
        if !radius.is_finite() {
            return;
        }
        let radius = radius.max(0.0);
        let dx = end.0 - start.0;
        let dy = end.1 - start.1;
        let length = (dx * dx + dy * dy).sqrt();
        if !length.is_finite() {
            return;
        }
        if length <= f32::EPSILON {
            self.dab(start.0, start.1, radius);
            return;
        }
        let spacing = radius.max(1.0);
        let steps = (length / spacing).ceil().max(1.0) as u32;
        for step in 0..=steps {
            let t = step as f32 / steps as f32;
            self.dab(start.0 + dx * t, start.1 + dy * t, radius);
        }
    }

    /// 填充矩形（含端点），坐标先归一化再夹到图像范围内。
    fn fill_rect(&mut self, x0: i64, y0: i64, x1: i64, y1: i64) {
        let (min_x, max_x) = (x0.min(x1), x0.max(x1));
        let (min_y, max_y) = (y0.min(y1), y0.max(y1));
        let width = i64::from(self.image.width());
        let height = i64::from(self.image.height());
        if width <= 0 || height <= 0 {
            return;
        }
        let min_x = min_x.max(0);
        let min_y = min_y.max(0);
        let max_x = max_x.min(width - 1);
        let max_y = max_y.min(height - 1);
        if min_x > max_x || min_y > max_y {
            return;
        }
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                self.put(x, y);
            }
        }
    }

    /// 矩形描边：厚度从边界向内收缩（夹在矩形内部）；厚度盖满整个矩形时退化为填充。
    fn outline_rect(&mut self, x0: i64, y0: i64, x1: i64, y1: i64, thickness: i64) {
        let (x0, x1) = (x0.min(x1), x0.max(x1));
        let (y0, y1) = (y0.min(y1), y0.max(y1));
        let thickness = thickness.max(1);
        let inner_left = x0 + thickness;
        let inner_right = x1 - thickness;
        let inner_top = y0 + thickness;
        let inner_bottom = y1 - thickness;
        if inner_left > inner_right || inner_top > inner_bottom {
            self.fill_rect(x0, y0, x1, y1);
            return;
        }
        // 上下两条横带贯穿整个宽度，左右两条竖带只填中间部分，四条带不重叠。
        self.fill_rect(x0, y0, x1, (y0 + thickness - 1).min(y1));
        self.fill_rect(x0, (y1 - thickness + 1).max(y0), x1, y1);
        self.fill_rect(x0, inner_top, (x0 + thickness - 1).min(x1), inner_bottom);
        self.fill_rect((x1 - thickness + 1).max(x0), inner_top, x1, inner_bottom);
    }

    /// 扫描线填充椭圆：每行只计算一维区间的起止 x，不分配逐像素缓冲。
    fn fill_ellipse(&mut self, x0: i64, y0: i64, x1: i64, y1: i64) {
        let (x0, x1) = (x0.min(x1), x0.max(x1));
        let (y0, y1) = (y0.min(y1), y0.max(y1));
        if x1 - x0 <= 1 || y1 - y0 <= 1 {
            // 退化成线/点：直接填充包围盒，保证至少画出一个点。
            self.fill_rect(x0, y0, x1, y1);
            return;
        }
        let center_x = (x0 + x1) as f64 / 2.0;
        let center_y = (y0 + y1) as f64 / 2.0;
        let radius_x = (x1 - x0) as f64 / 2.0;
        let radius_y = (y1 - y0) as f64 / 2.0;
        for y in y0..=y1 {
            let ny = (y as f64 - center_y) / radius_y;
            let half = radius_x * (1.0 - ny * ny).max(0.0).sqrt();
            let start = ((center_x - half).ceil() as i64).max(x0);
            let end = ((center_x + half).floor() as i64).min(x1);
            for x in start..=end {
                self.put(x, y);
            }
        }
    }

    /// 椭圆描边：外椭圆减去向内收缩 thickness 的内椭圆；厚度大于半径时退化为填充。
    fn outline_ellipse(&mut self, x0: i64, y0: i64, x1: i64, y1: i64, thickness: f64) {
        let (x0, x1) = (x0.min(x1), x0.max(x1));
        let (y0, y1) = (y0.min(y1), y0.max(y1));
        let thickness = thickness.max(1.0);
        if x1 - x0 <= 1 || y1 - y0 <= 1 {
            self.fill_rect(x0, y0, x1, y1);
            return;
        }
        let center_x = (x0 + x1) as f64 / 2.0;
        let center_y = (y0 + y1) as f64 / 2.0;
        let radius_x = (x1 - x0) as f64 / 2.0;
        let radius_y = (y1 - y0) as f64 / 2.0;
        let inner_radius_x = radius_x - thickness;
        let inner_radius_y = radius_y - thickness;
        if inner_radius_x <= 0.0 || inner_radius_y <= 0.0 {
            self.fill_ellipse(x0, y0, x1, y1);
            return;
        }
        for y in y0..=y1 {
            let ny = (y as f64 - center_y) / radius_y;
            let half = radius_x * (1.0 - ny * ny).max(0.0).sqrt();
            let outer_start = ((center_x - half).ceil() as i64).max(x0);
            let outer_end = ((center_x + half).floor() as i64).min(x1);
            if outer_start > outer_end {
                continue;
            }
            let inner_ny = (y as f64 - center_y) / inner_radius_y;
            let inner_span = if inner_ny.abs() <= 1.0 {
                let inner_half = inner_radius_x * (1.0 - inner_ny * inner_ny).max(0.0).sqrt();
                let inner_start = ((center_x - inner_half).ceil() as i64).max(x0);
                let inner_end = ((center_x + inner_half).floor() as i64).min(x1);
                (inner_start <= inner_end).then_some((inner_start, inner_end))
            } else {
                None
            };
            match inner_span {
                Some((inner_start, inner_end)) => {
                    let left_end = (inner_start - 1).min(outer_end);
                    for x in outer_start..=left_end {
                        self.put(x, y);
                    }
                    let right_start = (inner_end + 1).max(outer_start);
                    for x in right_start..=outer_end {
                        self.put(x, y);
                    }
                }
                None => {
                    for x in outer_start..=outer_end {
                        self.put(x, y);
                    }
                }
            }
        }
    }

    /// 扫描线填充三角形（用于箭头头部）。
    fn fill_triangle(&mut self, a: (f32, f32), b: (f32, f32), c: (f32, f32)) {
        let edges = [(a, b), (b, c), (c, a)];
        let min_y = a.1.min(b.1).min(c.1).floor() as i64;
        let max_y = a.1.max(b.1).max(c.1).ceil() as i64;
        let mut painted = false;
        for y in min_y..=max_y {
            let scan = y as f32;
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            for (start, end) in edges.iter().copied() {
                if (start.1 <= scan && end.1 > scan) || (end.1 <= scan && start.1 > scan) {
                    let t = (scan - start.1) / (end.1 - start.1);
                    let x = start.0 + t * (end.0 - start.0);
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                }
            }
            if min_x > max_x {
                continue;
            }
            let start_x = min_x.ceil() as i64;
            let end_x = max_x.floor() as i64;
            for x in start_x..=end_x {
                self.put(x, y);
                painted = true;
            }
        }
        if !painted {
            // 极细的三角形可能一行都扫不到，退化为一个圆点，避免箭头消失。
            self.dab((a.0 + b.0 + c.0) / 3.0, (a.1 + b.1 + c.1) / 3.0, 1.0);
        }
    }

    /// 箭头：从 start 到 end 画带圆头的线，再在 end 处填一个指向 end 的实心三角头。
    ///
    /// 箭头长度为 `4*thickness` 像素、半宽为长度的一半（约 53° 锥角），
    /// 超出图像的部分由 `put` 自动裁掉。
    fn arrow(&mut self, start: (f32, f32), end: (f32, f32), thickness: f32) {
        if !thickness.is_finite() {
            return;
        }
        let thickness = thickness.clamp(1.0, f32::from(MAX_STROKE_THICKNESS));
        let dx = end.0 - start.0;
        let dy = end.1 - start.1;
        let length = (dx * dx + dy * dy).sqrt();
        if !length.is_finite() {
            return;
        }
        let radius = thickness / 2.0;
        if length <= f32::EPSILON {
            // 起止点重合：只画一个圆点。
            self.dab(end.0, end.1, radius);
            return;
        }
        self.line(start, end, radius);
        let unit_x = dx / length;
        let unit_y = dy / length;
        let mut head_length = 4.0 * thickness;
        if head_length > length {
            head_length = length.max(2.0);
        }
        let half_width = head_length / 2.0;
        let base_x = end.0 - unit_x * head_length;
        let base_y = end.1 - unit_y * head_length;
        let normal_x = -unit_y;
        let normal_y = unit_x;
        let left = (
            base_x + normal_x * half_width,
            base_y + normal_y * half_width,
        );
        let right = (
            base_x - normal_x * half_width,
            base_y - normal_y * half_width,
        );
        self.fill_triangle(end, left, right);
    }
}

fn shape_thickness(shape: &ImageShape) -> u8 {
    shape.thickness.clamp(1, MAX_STROKE_THICKNESS)
}

/// 把一个矢量图形光栅化到画布上。坐标先按整图千分比换算成像素。
fn rasterize_shape(surface: &mut PaintSurface<'_>, shape: &ImageShape, width: u32, height: u32) {
    let left = per_mille_to_pixel(shape.left, width);
    let top = per_mille_to_pixel(shape.top, height);
    let right = per_mille_to_pixel(shape.right, width);
    let bottom = per_mille_to_pixel(shape.bottom, height);
    let thickness = i64::from(shape_thickness(shape));
    match shape.kind {
        ImageShapeKind::Rectangle => {
            let x0 = i64::from(left.min(right));
            let x1 = i64::from(left.max(right));
            let y0 = i64::from(top.min(bottom));
            let y1 = i64::from(top.max(bottom));
            if shape.filled {
                surface.fill_rect(x0, y0, x1, y1);
            } else {
                surface.outline_rect(x0, y0, x1, y1, thickness);
            }
        }
        ImageShapeKind::Ellipse => {
            let x0 = i64::from(left.min(right));
            let x1 = i64::from(left.max(right));
            let y0 = i64::from(top.min(bottom));
            let y1 = i64::from(top.max(bottom));
            if shape.filled {
                surface.fill_ellipse(x0, y0, x1, y1);
            } else {
                surface.outline_ellipse(x0, y0, x1, y1, thickness as f64);
            }
        }
        ImageShapeKind::Line => {
            // 直线固定从 (left, top) 画到 (right, bottom)，保留方向。
            surface.line(
                (left as f32, top as f32),
                (right as f32, bottom as f32),
                thickness as f32 / 2.0,
            );
        }
        ImageShapeKind::Arrow => {
            surface.arrow(
                (left as f32, top as f32),
                (right as f32, bottom as f32),
                thickness as f32,
            );
        }
    }
}

/// 绘制画笔笔画（按列表顺序），橡皮擦笔画恢复手工编辑前的像素。
fn paint_strokes(
    image: &mut GrayImage,
    pristine: Option<&GrayImage>,
    strokes: &[ImageStroke],
    brush_size: u8,
    paint_color: u32,
) {
    if strokes.is_empty() {
        return;
    }
    let width = image.width();
    let height = image.height();
    // brush_size 视为直径（像素），1 像素宽的笔刷半径为 0.5。
    let radius = f32::from(brush_size.max(1)) / 2.0;
    let value = paint_luma(paint_color);
    for stroke in strokes {
        if stroke.points.is_empty() {
            continue;
        }
        let mut surface = PaintSurface::new(&mut *image, pristine, value, stroke.erase);
        let points = stroke
            .points
            .iter()
            .map(|(x, y)| {
                (
                    per_mille_to_pixel(*x, width) as f32,
                    per_mille_to_pixel(*y, height) as f32,
                )
            })
            .collect::<Vec<_>>();
        if points.len() == 1 {
            surface.dab(points[0].0, points[0].1, radius);
            continue;
        }
        for pair in points.windows(2) {
            surface.line(pair[0], pair[1], radius);
        }
    }
}

/// 绘制矢量图形（按列表顺序），橡皮擦图形同样恢复手工编辑前的像素。
fn paint_shapes(image: &mut GrayImage, pristine: Option<&GrayImage>, shapes: &[ImageShape]) {
    if shapes.is_empty() {
        return;
    }
    let width = image.width();
    let height = image.height();
    for shape in shapes {
        let mut surface =
            PaintSurface::new(&mut *image, pristine, paint_luma(shape.color), shape.erase);
        rasterize_shape(&mut surface, shape, width, height);
    }
}

/// 手工编辑光栅化入口。
///
/// 语义（与 UI 编辑器叠加层一致）：
/// - 所有坐标都是“当前（裁剪前）整图”的 0–1000 千分比，x 映射到 `0..=width-1`。
/// - 绘制顺序：先按列表顺序画笔画，再按列表顺序画图形；后画的覆盖先画的。
/// - 全部绘制在整图上完成，裁剪在最后一步执行。
/// - `erase` 的笔画/图形从手工编辑前的图像副本恢复像素（而不是涂抹颜色）。
/// - `brush_size` 是笔刷直径（像素，`1..=64`）；图形 `thickness` 是描边/线宽像素
///   （`1..=64`）。矩形、椭圆描边从边界向内收缩并夹在图形内部；直线、箭头用
///   `thickness/2` 半径的圆点串成，实际宽度约 `2*floor(thickness/2)+1` 像素；
///   箭头头部长度 `4*thickness`、底宽 `4*thickness`，始终实心（箭头不受 `filled`
///   影响，`filled` 只对矩形和椭圆有效）。
/// - 退化图形（宽高为 0、起止点重合、反向坐标、厚度盖满图形）都不会 panic：
///   点和线退化为一个圆点，矩形/椭圆退化为包围盒填充。
fn edit_image(
    mut image: GrayImage,
    crop_left: u16,
    crop_top: u16,
    crop_right: u16,
    crop_bottom: u16,
    brush_size: u8,
    paint_color: u32,
    strokes: &[ImageStroke],
    shapes: &[ImageShape],
) -> GrayImage {
    if image.width() == 0 || image.height() == 0 {
        return image;
    }
    // 只有存在擦除操作时才复制原始底图，普通绘制不付这份拷贝成本。
    let needs_pristine =
        strokes.iter().any(|stroke| stroke.erase) || shapes.iter().any(|shape| shape.erase);
    let pristine = needs_pristine.then(|| image.clone());
    paint_strokes(
        &mut image,
        pristine.as_ref(),
        strokes,
        brush_size,
        paint_color,
    );
    paint_shapes(&mut image, pristine.as_ref(), shapes);
    let left = (image.width() * u32::from(crop_left.min(999)) / 1000).min(image.width() - 1);
    let top = (image.height() * u32::from(crop_top.min(999)) / 1000).min(image.height() - 1);
    let right =
        (image.width() * u32::from(crop_right.min(1000)) / 1000).clamp(left + 1, image.width());
    let bottom =
        (image.height() * u32::from(crop_bottom.min(1000)) / 1000).clamp(top + 1, image.height());
    image::imageops::crop_imm(&image, left, top, right - left, bottom - top).to_image()
}

fn sobel_edges(image: &GrayImage, threshold: u8) -> GrayImage {
    let mut edges = GrayImage::new(image.width(), image.height());
    let width = image.width() as i32;
    let height = image.height() as i32;
    for y in 0..height {
        for x in 0..width {
            let mut horizontal = 0_i32;
            let mut vertical = 0_i32;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let sample_x = (x + dx).clamp(0, width - 1) as u32;
                    let sample_y = (y + dy).clamp(0, height - 1) as u32;
                    let value = i32::from(image.get_pixel(sample_x, sample_y).0[0]);
                    let horizontal_weight = match (dx, dy) {
                        (-1, -1) | (-1, 1) => -1,
                        (1, -1) | (1, 1) => 1,
                        (-1, 0) => -2,
                        (1, 0) => 2,
                        _ => 0,
                    };
                    let vertical_weight = match (dx, dy) {
                        (-1, -1) | (1, -1) => -1,
                        (-1, 1) | (1, 1) => 1,
                        (0, -1) => -2,
                        (0, 1) => 2,
                        _ => 0,
                    };
                    horizontal += value * horizontal_weight;
                    vertical += value * vertical_weight;
                }
            }
            let magnitude = (horizontal * horizontal + vertical * vertical) as f64;
            let value = if magnitude.sqrt() >= f64::from(threshold) {
                255
            } else {
                0
            };
            edges.put_pixel(x as u32, y as u32, Luma([value]));
        }
    }
    edges
}

fn resize_gray(image: &GrayImage, scale: u32) -> GrayImage {
    if scale <= 1 {
        return image.clone();
    }
    let width = (image.width() / scale).max(1);
    let height = (image.height() / scale).max(1);
    image::imageops::resize(image, width, height, FilterType::Triangle)
}

fn crop_search_region(
    screen: &GrayImage,
    template: &GrayImage,
    predicted_x: u32,
    predicted_y: u32,
    radius: u32,
) -> Option<(u32, u32, GrayImage)> {
    let left = predicted_x.saturating_sub(radius);
    let top = predicted_y.saturating_sub(radius);
    let right = predicted_x
        .saturating_add(radius)
        .saturating_add(template.width())
        .min(screen.width());
    let bottom = predicted_y
        .saturating_add(radius)
        .saturating_add(template.height())
        .min(screen.height());
    let width = right.saturating_sub(left);
    let height = bottom.saturating_sub(top);
    if width < template.width() || height < template.height() {
        return None;
    }
    Some((
        left,
        top,
        image::imageops::crop_imm(screen, left, top, width, height).to_image(),
    ))
}

fn best_match(image: &GrayImage, template: &GrayImage) -> Option<(u32, u32, f32)> {
    if template.width() > image.width() || template.height() > image.height() {
        return None;
    }

    let template_values: Vec<f64> = template
        .pixels()
        .map(|pixel| f64::from(pixel.0[0]))
        .collect();
    let template_mean = template_values.iter().sum::<f64>() / template_values.len() as f64;
    let centered_template: Vec<f64> = template_values
        .iter()
        .map(|value| value - template_mean)
        .collect();
    let template_variance = centered_template
        .iter()
        .map(|value| value * value)
        .sum::<f64>();
    if template_variance <= f64::EPSILON {
        return None;
    }

    let stride = image.width() as usize + 1;
    let integral_len = stride * (image.height() as usize + 1);
    let mut sums = vec![0.0_f64; integral_len];
    let mut squares = vec![0.0_f64; integral_len];
    for y in 0..image.height() as usize {
        let mut row_sum = 0.0;
        let mut row_squares = 0.0;
        for x in 0..image.width() as usize {
            let value = f64::from(image.get_pixel(x as u32, y as u32).0[0]);
            row_sum += value;
            row_squares += value * value;
            let index = (y + 1) * stride + x + 1;
            sums[index] = sums[index - stride] + row_sum;
            squares[index] = squares[index - stride] + row_squares;
        }
    }

    let patch_area = f64::from(template.width()) * f64::from(template.height());
    let last_x = image.width() - template.width();
    let last_y = image.height() - template.height();
    let mut best = None;
    for y in 0..=last_y {
        for x in 0..=last_x {
            let x0 = x as usize;
            let y0 = y as usize;
            let x1 = x0 + template.width() as usize;
            let y1 = y0 + template.height() as usize;
            let sum = rect_sum(&sums, stride, x0, y0, x1, y1);
            let sum_squares = rect_sum(&squares, stride, x0, y0, x1, y1);
            let image_variance = (sum_squares - sum * sum / patch_area).max(0.0);
            if image_variance <= f64::EPSILON {
                continue;
            }

            let mut dot = 0.0;
            for template_y in 0..template.height() {
                let image_row = (y + template_y) * image.width() + x;
                let template_row = template_y * template.width();
                for template_x in 0..template.width() {
                    let pixel = f64::from(image.as_raw()[(image_row + template_x) as usize]);
                    dot += pixel * centered_template[(template_row + template_x) as usize];
                }
            }
            let score = (dot / (image_variance * template_variance).sqrt()).clamp(-1.0, 1.0);
            if best.is_none_or(|(_, _, best_score)| score > best_score) {
                best = Some((x, y, score));
            }
        }
    }
    best.map(|(x, y, score)| (x, y, score as f32))
}

fn rect_sum(integral: &[f64], stride: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> f64 {
    integral[y1 * stride + x1] - integral[y0 * stride + x1] - integral[y1 * stride + x0]
        + integral[y0 * stride + x0]
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GrayImage, Luma, Rgb, Rgba};

    #[test]
    fn solid_template_requires_a_complete_rectangle() {
        let mut screen = GrayImage::new(10, 9);
        let template = GrayImage::from_pixel(4, 3, Luma([93]));
        image::imageops::replace(&mut screen, &template, 6, 6);
        assert_eq!(match_gray_template(&screen, &template), Some((6, 6, 1.0)));
        screen.put_pixel(7, 7, Luma([92]));
        assert_eq!(match_gray_template(&screen, &template), None);
    }

    #[test]
    fn tiny_checkerboard_at_screen_edge() {
        let mut screen = GrayImage::new(21, 17);
        let template = GrayImage::from_raw(2, 2, vec![0, 255, 255, 0]).unwrap();
        image::imageops::replace(&mut screen, &template, 19, 15);
        assert_eq!(match_gray_template(&screen, &template), Some((19, 15, 1.0)));
        assert_eq!(
            match_gray_template(&GrayImage::new(21, 17), &template),
            None
        );
    }
    #[test]
    fn screen_preview_render_image_resizes_and_converts_to_bgra() {
        let source = RgbaImage::from_pixel(8, 4, Rgba([10, 20, 30, 255]));
        let rendered = screen_preview_render_image(source, 4).unwrap();
        let bytes = rendered.as_bytes(0).unwrap();
        assert_eq!(bytes.len(), 4 * 2 * 4);
        assert_eq!(&bytes[..4], &[30, 20, 10, 255]);
    }

    #[test]
    fn preprocessed_screen_preview_applies_operations_without_disk_round_trip() {
        let source = RgbaImage::from_pixel(8, 4, Rgba([10, 20, 30, 255]));
        let rendered = preprocessed_screen_preview_render_image(
            &source,
            4,
            &[ImagePreprocess::Threshold(128)],
        )
        .unwrap();
        let bytes = rendered.as_bytes(0).unwrap();
        assert_eq!(bytes.len(), 4 * 2 * 4);
        assert_eq!(&bytes[..4], &[0, 0, 0, 255]);
    }

    #[test]
    fn manual_edit_crops_by_percentage() {
        let image = GrayImage::from_pixel(100, 40, Luma([10]));
        let edited = edit_image(image, 0, 0, 500, 500, 4, 0xFF_0000, &[], &[]);
        assert_eq!((edited.width(), edited.height()), (50, 20));
    }

    #[test]
    fn processed_image_can_be_saved_as_png() {
        let directory =
            std::env::temp_dir().join(format!("kmauto-save-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("source.png");
        let output = directory.join("nested").join("output.png");
        image::RgbImage::from_pixel(4, 4, Rgb([200, 10, 10]))
            .save_with_format(&source, image::ImageFormat::Png)
            .unwrap();

        save_processed_image(
            source.to_str().unwrap(),
            &[ImagePreprocess::Threshold(128)],
            &output,
        )
        .unwrap();

        let saved = image::open(&output).unwrap();
        assert_eq!((saved.width(), saved.height()), (4, 4));
        let _ = std::fs::remove_dir_all(&directory);
    }

    fn make_shape(
        kind: ImageShapeKind,
        (left, top, right, bottom): (u16, u16, u16, u16),
        color: u32,
        thickness: u8,
        filled: bool,
        erase: bool,
    ) -> ImageShape {
        ImageShape {
            kind,
            left,
            top,
            right,
            bottom,
            color,
            thickness,
            filled,
            erase,
        }
    }

    fn paint_stroke(points: Vec<(u16, u16)>, erase: bool) -> ImageStroke {
        ImageStroke { points, erase }
    }

    fn paint_count(image: &GrayImage, value: u8) -> usize {
        image.pixels().filter(|pixel| pixel.0[0] == value).count()
    }

    #[test]
    fn paint_color_is_converted_to_luma() {
        // BT.709 亮度：红 54、绿 182、蓝 18、白 255。
        for (color, expected) in [
            (0xFF_0000_u32, 54_u8),
            (0x00_FF00, 182),
            (0x00_00FF, 18),
            (0xFF_FFFF, 255),
        ] {
            let image = GrayImage::from_pixel(10, 10, Luma([0]));
            let strokes = [paint_stroke(vec![(500, 500)], false)];
            let edited = edit_image(image, 0, 0, 1000, 1000, 1, color, &strokes, &[]);
            assert_eq!(edited.get_pixel(4, 4).0[0], expected, "颜色 {color:#08X}");
            assert_eq!(paint_count(&edited, expected), 1, "颜色 {color:#08X}");
        }
    }

    #[test]
    fn filled_rectangle_paints_expected_region() {
        let image = GrayImage::from_pixel(100, 100, Luma([0]));
        let shape = make_shape(
            ImageShapeKind::Rectangle,
            (250, 250, 750, 750),
            0xFF_0000,
            1,
            true,
            false,
        );
        let edited = edit_image(image, 0, 0, 1000, 1000, 1, 0, &[], &[shape]);
        assert_eq!((edited.width(), edited.height()), (100, 100));
        // 千分比 250/750 → 像素 24/74（含端点），红色亮度 54。
        assert_eq!(edited.get_pixel(24, 24).0[0], 54);
        assert_eq!(edited.get_pixel(74, 74).0[0], 54);
        assert_eq!(edited.get_pixel(50, 50).0[0], 54);
        assert_eq!(edited.get_pixel(23, 50).0[0], 0);
        assert_eq!(edited.get_pixel(75, 50).0[0], 0);
        assert_eq!(edited.get_pixel(50, 23).0[0], 0);
        assert_eq!(edited.get_pixel(50, 75).0[0], 0);
        assert_eq!(paint_count(&edited, 54), 51 * 51);
    }

    #[test]
    fn rectangle_outline_respects_thickness() {
        let image = GrayImage::from_pixel(100, 100, Luma([0]));
        let shape = make_shape(
            ImageShapeKind::Rectangle,
            (100, 100, 900, 900),
            0xFF_FFFF,
            5,
            false,
            false,
        );
        let edited = edit_image(image, 0, 0, 1000, 1000, 1, 0, &[], &[shape]);
        // 千分比 100/900 → 像素 9/89；厚度 5 从边界向内收缩。
        assert_eq!(edited.get_pixel(9, 50).0[0], 255);
        assert_eq!(edited.get_pixel(13, 50).0[0], 255);
        assert_eq!(edited.get_pixel(14, 50).0[0], 0);
        assert_eq!(edited.get_pixel(50, 9).0[0], 255);
        assert_eq!(edited.get_pixel(50, 13).0[0], 255);
        assert_eq!(edited.get_pixel(50, 14).0[0], 0);
        assert_eq!(edited.get_pixel(50, 50).0[0], 0);
        assert_eq!(edited.get_pixel(8, 50).0[0], 0);
        // 上/下横带各 5*81 像素，左右竖带各 71*5 像素。
        assert_eq!(paint_count(&edited, 255), 2 * (5 * 81) + 2 * (71 * 5));
    }

    #[test]
    fn filled_ellipse_paints_inside_bbox_only() {
        let image = GrayImage::from_pixel(200, 200, Luma([0]));
        let shape = make_shape(
            ImageShapeKind::Ellipse,
            (250, 250, 750, 750),
            0xFF_FFFF,
            1,
            true,
            false,
        );
        let edited = edit_image(image, 0, 0, 1000, 1000, 1, 0, &[], &[shape]);
        // 千分比 250/750 → 像素 49/149，圆心 (99,99)。
        assert_eq!(edited.get_pixel(99, 99).0[0], 255);
        assert_eq!(edited.get_pixel(49, 99).0[0], 255);
        assert_eq!(edited.get_pixel(0, 0).0[0], 0);
        // 包围盒角落在椭圆外。
        assert_eq!(edited.get_pixel(49, 49).0[0], 0);
        assert!(paint_count(&edited, 255) > 5_000);
    }

    #[test]
    fn ellipse_outline_is_hollow() {
        let image = GrayImage::from_pixel(200, 200, Luma([0]));
        let shape = make_shape(
            ImageShapeKind::Ellipse,
            (250, 250, 750, 750),
            0xFF_FFFF,
            5,
            false,
            false,
        );
        let edited = edit_image(image, 0, 0, 1000, 1000, 1, 0, &[], &[shape]);
        assert_eq!(edited.get_pixel(99, 99).0[0], 0, "椭圆中心应为空心");
        assert_eq!(edited.get_pixel(49, 99).0[0], 255, "左边界应描边");
        assert_eq!(edited.get_pixel(149, 99).0[0], 255, "右边界应描边");
        assert_eq!(edited.get_pixel(99, 49).0[0], 255, "上边界应描边");
        let painted = paint_count(&edited, 255);
        assert!(painted > 500, "描边像素过少：{painted}");
        assert!(painted < 5_000, "描边疑似被填充：{painted}");
    }

    #[test]
    fn line_draws_non_empty() {
        let image = GrayImage::from_pixel(100, 100, Luma([0]));
        let shape = make_shape(
            ImageShapeKind::Line,
            (100, 100, 900, 900),
            0xFF_FFFF,
            3,
            false,
            false,
        );
        let edited = edit_image(image, 0, 0, 1000, 1000, 1, 0, &[], &[shape]);
        // 千分比 100/900 → 像素 9/89。
        assert_eq!(edited.get_pixel(9, 9).0[0], 255);
        assert_eq!(edited.get_pixel(89, 89).0[0], 255);
        assert!(paint_count(&edited, 255) >= 100);
    }

    #[test]
    fn arrow_draws_filled_head() {
        let image = GrayImage::from_pixel(100, 100, Luma([0]));
        let line = make_shape(
            ImageShapeKind::Line,
            (100, 100, 900, 900),
            0xFF_FFFF,
            3,
            false,
            false,
        );
        let arrow = make_shape(
            ImageShapeKind::Arrow,
            (100, 100, 900, 900),
            0xFF_FFFF,
            3,
            false,
            false,
        );
        let line_image = edit_image(image.clone(), 0, 0, 1000, 1000, 1, 0, &[], &[line]);
        let arrow_image = edit_image(image, 0, 0, 1000, 1000, 1, 0, &[], &[arrow]);
        let line_pixels = paint_count(&line_image, 255);
        let arrow_pixels = paint_count(&arrow_image, 255);
        assert!(line_pixels > 0);
        assert!(arrow_pixels > line_pixels, "箭头应比同参数直线更大");
        assert_eq!(arrow_image.get_pixel(89, 89).0[0], 255);
        // 箭头头部在末端向两侧张开：同一行比线身更宽。
        assert_eq!(line_image.get_pixel(79, 85).0[0], 0);
        assert_eq!(arrow_image.get_pixel(79, 85).0[0], 255);
    }

    #[test]
    fn shapes_paint_over_strokes() {
        let image = GrayImage::from_pixel(100, 100, Luma([0]));
        let strokes = [paint_stroke(vec![(0, 500), (1000, 500)], false)];
        let shape = make_shape(
            ImageShapeKind::Rectangle,
            (0, 0, 1000, 1000),
            0xFF_0000,
            1,
            true,
            false,
        );
        let edited = edit_image(image, 0, 0, 1000, 1000, 20, 0xFF_FFFF, &strokes, &[shape]);
        // 先画白色笔画，后画的红色矩形覆盖整图 → 最终是红色亮度 54。
        assert_eq!(edited.get_pixel(50, 49).0[0], 54);
        assert_eq!(paint_count(&edited, 255), 0);
    }

    #[test]
    fn eraser_stroke_restores_pristine_pixels() {
        let image = GrayImage::from_fn(64, 64, |x, y| Luma([((x * 5 + y * 3) % 251) as u8]));
        let strokes = [
            paint_stroke(vec![(100, 100), (900, 900)], false),
            paint_stroke(vec![(100, 100), (900, 900)], true),
        ];
        let edited = edit_image(
            image.clone(),
            0,
            0,
            1000,
            1000,
            12,
            0xFF_FFFF,
            &strokes,
            &[],
        );
        assert_eq!(edited, image, "擦除笔画应完全恢复原始像素");
    }

    #[test]
    fn eraser_shape_restores_pristine_pixels() {
        let image = GrayImage::from_fn(64, 64, |x, y| Luma([((x * 7 + y * 11) % 251) as u8]));
        let shapes = [
            make_shape(
                ImageShapeKind::Rectangle,
                (200, 200, 800, 800),
                0xFF_FFFF,
                10,
                true,
                false,
            ),
            make_shape(
                ImageShapeKind::Rectangle,
                (200, 200, 800, 800),
                0,
                5,
                true,
                true,
            ),
            make_shape(
                ImageShapeKind::Ellipse,
                (200, 200, 800, 800),
                0,
                5,
                false,
                true,
            ),
        ];
        let edited = edit_image(image.clone(), 0, 0, 1000, 1000, 1, 0, &[], &shapes);
        assert_eq!(edited, image, "擦除图形应恢复原始像素而不是涂黑");
    }

    #[test]
    fn crop_is_applied_after_shapes() {
        let image = GrayImage::from_pixel(100, 100, Luma([0]));
        // 整图矩形：先绘制后裁剪，裁剪结果应全白。
        let full = make_shape(
            ImageShapeKind::Rectangle,
            (0, 0, 1000, 1000),
            0xFF_FFFF,
            1,
            true,
            false,
        );
        let cropped = edit_image(
            image.clone(),
            0,
            0,
            500,
            500,
            1,
            0,
            &[],
            std::slice::from_ref(&full),
        );
        assert_eq!((cropped.width(), cropped.height()), (50, 50));
        assert!(cropped.pixels().all(|pixel| pixel.0[0] == 255));

        // 右下角图形按整图坐标绘制，左上角裁剪里不应出现。
        let corner = make_shape(
            ImageShapeKind::Rectangle,
            (800, 800, 1000, 1000),
            0xFF_FFFF,
            1,
            true,
            false,
        );
        let cropped = edit_image(
            image,
            0,
            0,
            500,
            500,
            1,
            0,
            &[],
            std::slice::from_ref(&corner),
        );
        assert!(cropped.pixels().all(|pixel| pixel.0[0] == 0));
    }

    #[test]
    fn reversed_rectangle_bounds_are_normalized() {
        let image = GrayImage::from_pixel(100, 100, Luma([0]));
        let shape = make_shape(
            ImageShapeKind::Rectangle,
            (900, 900, 100, 100),
            0xFF_FFFF,
            1,
            true,
            false,
        );
        let edited = edit_image(image, 0, 0, 1000, 1000, 1, 0, &[], &[shape]);
        // 反转坐标按 100/900 → 像素 9/89 归一化。
        assert_eq!(edited.get_pixel(50, 50).0[0], 255);
        assert_eq!(edited.get_pixel(0, 0).0[0], 0);
        assert_eq!(paint_count(&edited, 255), 81 * 81);
    }

    #[test]
    fn degenerate_shapes_do_not_panic() {
        let image = GrayImage::from_pixel(64, 64, Luma([0]));
        let shapes = [
            make_shape(
                ImageShapeKind::Rectangle,
                (500, 500, 500, 500),
                0xFF_FFFF,
                1,
                true,
                false,
            ),
            make_shape(
                ImageShapeKind::Rectangle,
                (500, 500, 500, 500),
                0xFF_FFFF,
                64,
                false,
                false,
            ),
            make_shape(
                ImageShapeKind::Ellipse,
                (500, 500, 500, 500),
                0xFF_FFFF,
                64,
                true,
                false,
            ),
            make_shape(
                ImageShapeKind::Ellipse,
                (500, 500, 500, 500),
                0xFF_FFFF,
                64,
                false,
                false,
            ),
            make_shape(
                ImageShapeKind::Line,
                (500, 500, 500, 500),
                0xFF_FFFF,
                64,
                false,
                false,
            ),
            make_shape(
                ImageShapeKind::Arrow,
                (500, 500, 500, 500),
                0xFF_FFFF,
                64,
                false,
                false,
            ),
            make_shape(
                ImageShapeKind::Line,
                (0, 0, 1000, 0),
                0xFF_FFFF,
                1,
                false,
                false,
            ),
            make_shape(
                ImageShapeKind::Arrow,
                (0, 0, 1000, 0),
                0xFF_FFFF,
                1,
                false,
                false,
            ),
            make_shape(
                ImageShapeKind::Rectangle,
                (900, 900, 100, 100),
                0xFF_FFFF,
                2,
                true,
                false,
            ),
        ];
        let edited = edit_image(image, 0, 0, 1000, 1000, 1, 0, &[], &shapes);
        assert_eq!((edited.width(), edited.height()), (64, 64));
        assert!(paint_count(&edited, 255) > 0);
    }

    #[test]
    fn single_point_shapes_paint_a_dab() {
        for kind in [
            ImageShapeKind::Rectangle,
            ImageShapeKind::Ellipse,
            ImageShapeKind::Line,
            ImageShapeKind::Arrow,
        ] {
            for filled in [true, false] {
                let image = GrayImage::from_pixel(64, 64, Luma([0]));
                let shape = make_shape(kind, (500, 500, 500, 500), 0xFF_FFFF, 1, filled, false);
                let edited = edit_image(image, 0, 0, 1000, 1000, 1, 0, &[], &[shape]);
                // 千分比 500 → 像素 31；退化图形至少画出一个点。
                assert_eq!(
                    edited.get_pixel(31, 31).0[0],
                    255,
                    "{kind:?} filled={filled} 退化图形应画出一个点"
                );
            }
        }
    }

    // ---- 新增 ImagePreprocess 算子：全部确定性测试，不依赖屏幕 ----

    #[test]
    fn resize_preprocess_changes_dimensions_and_skips_noop() {
        let image = GrayImage::from_fn(200, 100, |x, y| Luma([((x + y) % 256) as u8]));
        let resized = preprocess_image(
            image.clone(),
            &[ImagePreprocess::Resize {
                width: 50,
                height: 25,
            }],
        );
        assert_eq!((resized.width(), resized.height()), (50, 25));
        // 同尺寸为 no-op。
        let same = preprocess_image(
            image.clone(),
            &[ImagePreprocess::Resize {
                width: 200,
                height: 100,
            }],
        );
        assert_eq!(same, image);
        // 0 尺寸不 panic 且原样返回。
        let zero = preprocess_image(
            image.clone(),
            &[ImagePreprocess::Resize {
                width: 0,
                height: 10,
            }],
        );
        assert_eq!(zero, image);
    }

    #[test]
    fn flip_preprocess_moves_pixels() {
        let mut image = GrayImage::from_pixel(4, 3, Luma([0]));
        image.put_pixel(0, 0, Luma([255]));
        let horizontal = preprocess_image(
            image.clone(),
            &[ImagePreprocess::Flip {
                mode: FlipMode::Horizontal,
            }],
        );
        assert_eq!(horizontal.get_pixel(3, 0).0[0], 255);
        assert_eq!(horizontal.get_pixel(0, 0).0[0], 0);
        let vertical = preprocess_image(
            image.clone(),
            &[ImagePreprocess::Flip {
                mode: FlipMode::Vertical,
            }],
        );
        assert_eq!(vertical.get_pixel(0, 2).0[0], 255);
        assert_eq!(vertical.get_pixel(0, 0).0[0], 0);
        let both = preprocess_image(
            image,
            &[ImagePreprocess::Flip {
                mode: FlipMode::Both,
            }],
        );
        assert_eq!(both.get_pixel(3, 2).0[0], 255);
        assert_eq!(both.get_pixel(0, 0).0[0], 0);
    }

    #[test]
    fn rotate_preprocess_supports_right_angles_only() {
        let mut image = GrayImage::from_pixel(4, 2, Luma([0]));
        image.put_pixel(0, 0, Luma([255]));
        // 顺时针 90°：4×2 -> 2×4，(0,0) -> (1,0)。
        let rotated = preprocess_image(image.clone(), &[ImagePreprocess::Rotate { degrees: 90 }]);
        assert_eq!((rotated.width(), rotated.height()), (2, 4));
        assert_eq!(rotated.get_pixel(1, 0).0[0], 255);
        // 180°：尺寸不变，(0,0) -> (3,1)。
        let rotated = preprocess_image(image.clone(), &[ImagePreprocess::Rotate { degrees: 180 }]);
        assert_eq!((rotated.width(), rotated.height()), (4, 2));
        assert_eq!(rotated.get_pixel(3, 1).0[0], 255);
        // 270°：4×2 -> 2×4，(0,0) -> (0,3)。
        let rotated = preprocess_image(image.clone(), &[ImagePreprocess::Rotate { degrees: 270 }]);
        assert_eq!((rotated.width(), rotated.height()), (2, 4));
        assert_eq!(rotated.get_pixel(0, 3).0[0], 255);
        // 不支持的角度是文档化 no-op。
        let unsupported =
            preprocess_image(image.clone(), &[ImagePreprocess::Rotate { degrees: 45 }]);
        assert_eq!(unsupported, image);
    }

    #[test]
    fn invert_preprocess_complements_pixels() {
        let image = GrayImage::from_fn(3, 3, |x, y| Luma([((x * 40 + y * 10) % 256) as u8]));
        let inverted = preprocess_image(image.clone(), &[ImagePreprocess::Invert]);
        for (x, y) in [(0, 0), (1, 2), (2, 2)] {
            assert_eq!(
                inverted.get_pixel(x, y).0[0],
                255 - image.get_pixel(x, y).0[0]
            );
        }
    }

    #[test]
    fn median_blur_removes_salt_noise() {
        let mut image = GrayImage::from_pixel(9, 9, Luma([100]));
        image.put_pixel(4, 4, Luma([0]));
        image.put_pixel(2, 2, Luma([255]));
        let filtered = preprocess_image(image, &[ImagePreprocess::MedianBlur { radius: 1 }]);
        assert_eq!((filtered.width(), filtered.height()), (9, 9));
        // 3×3 窗口内只有一个噪声点，中值应恢复背景值 100（含边界复制区域）。
        assert!(
            filtered.pixels().all(|pixel| pixel.0[0] == 100),
            "中值滤波应去除孤立噪点"
        );
    }

    /// 确定性 LCG，用作测试像素噪声源（不依赖 rand 的线程/版本行为）。
    fn test_noise(seed: &mut u64) -> u8 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 33) as u8
    }

    /// 朴素 2D 窗口中值（含边界复制），作为优化实现的正确性参照。
    fn naive_median(image: &GrayImage, radius: i32) -> GrayImage {
        let (width, height) = (image.width(), image.height());
        GrayImage::from_fn(width, height, |x, y| {
            let mut samples = Vec::with_capacity(((2 * radius + 1) * (2 * radius + 1)) as usize);
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    let sample_x = (x as i32 + dx).clamp(0, width as i32 - 1) as u32;
                    let sample_y = (y as i32 + dy).clamp(0, height as i32 - 1) as u32;
                    samples.push(image.get_pixel(sample_x, sample_y).0[0]);
                }
            }
            samples.sort_unstable();
            Luma([samples[samples.len() / 2]])
        })
    }

    /// 朴素 2D 窗口膨胀/腐蚀（含边界复制），作为可分离实现的正确性参照。
    fn naive_morphology(image: &GrayImage, radius: i32, dilate: bool) -> GrayImage {
        let (width, height) = (image.width(), image.height());
        GrayImage::from_fn(width, height, |x, y| {
            let mut value: Option<u8> = None;
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    let sample_x = (x as i32 + dx).clamp(0, width as i32 - 1) as u32;
                    let sample_y = (y as i32 + dy).clamp(0, height as i32 - 1) as u32;
                    let sample = image.get_pixel(sample_x, sample_y).0[0];
                    value = Some(match value {
                        None => sample,
                        Some(current) => {
                            if dilate {
                                current.max(sample)
                            } else {
                                current.min(sample)
                            }
                        }
                    });
                }
            }
            Luma([value.unwrap_or(0)])
        })
    }

    #[test]
    fn median_and_morphology_match_naive_reference() {
        let mut seed = 0x5EED_u64;
        let image = GrayImage::from_fn(23, 17, |_, _| Luma([test_noise(&mut seed)]));
        // 优化实现（滑动直方图 / 可分离滤波）必须与朴素 2D 窗口逐像素一致。
        for radius in [1_u8, 2, 7] {
            let optimized =
                preprocess_image(image.clone(), &[ImagePreprocess::MedianBlur { radius }]);
            assert_eq!(
                optimized,
                naive_median(&image, i32::from(radius)),
                "中值滤波 r={radius} 与朴素实现不一致"
            );
        }
        for radius in [1_u8, 3, 7] {
            let dilated = preprocess_image(image.clone(), &[ImagePreprocess::Dilate { radius }]);
            assert_eq!(
                dilated,
                naive_morphology(&image, i32::from(radius), true),
                "膨胀 r={radius} 与朴素实现不一致"
            );
            let eroded = preprocess_image(image.clone(), &[ImagePreprocess::Erode { radius }]);
            assert_eq!(
                eroded,
                naive_morphology(&image, i32::from(radius), false),
                "腐蚀 r={radius} 与朴素实现不一致"
            );
        }
    }

    #[test]
    fn dilate_and_erode_use_window_extremes() {
        let mut image = GrayImage::from_pixel(7, 7, Luma([50]));
        image.put_pixel(3, 3, Luma([200]));
        image.put_pixel(1, 1, Luma([10]));
        let dilated = preprocess_image(image.clone(), &[ImagePreprocess::Dilate { radius: 1 }]);
        assert_eq!(dilated.get_pixel(3, 3).0[0], 200);
        assert_eq!(dilated.get_pixel(4, 4).0[0], 200, "膨胀应把 200 扩散到邻域");
        assert_eq!(dilated.get_pixel(5, 5).0[0], 50);
        let eroded = preprocess_image(image, &[ImagePreprocess::Erode { radius: 1 }]);
        assert_eq!(eroded.get_pixel(1, 1).0[0], 10);
        assert_eq!(eroded.get_pixel(2, 2).0[0], 10, "腐蚀应把 10 扩散到邻域");
        assert_eq!(eroded.get_pixel(0, 0).0[0], 10, "边界复制后角落也能看到 10");
        assert_eq!(eroded.get_pixel(4, 4).0[0], 50);
    }

    #[test]
    fn dilation_expands_bright_foreground_and_erosion_shrinks_it() {
        let mut image = GrayImage::from_pixel(9, 9, Luma([0]));
        for y in 3..6 {
            for x in 3..6 {
                image.put_pixel(x, y, Luma([255]));
            }
        }
        let bright_pixels =
            |image: &GrayImage| image.pixels().filter(|pixel| pixel.0[0] == 255).count();
        assert_eq!(bright_pixels(&image), 9);

        let dilated = preprocess_image(image.clone(), &[ImagePreprocess::Dilate { radius: 1 }]);
        let eroded = preprocess_image(image, &[ImagePreprocess::Erode { radius: 1 }]);
        assert!(bright_pixels(&dilated) > 9);
        assert!(bright_pixels(&eroded) < 9);
    }

    #[test]
    fn sharpen_preprocess_increases_edge_contrast() {
        // 左半 100、右半 200 的竖直边缘。
        let image = GrayImage::from_fn(16, 8, |x, _| Luma([if x < 8 { 100 } else { 200 }]));
        let sharpened = preprocess_image(image.clone(), &[ImagePreprocess::Sharpen { amount: 50 }]);
        let before = i32::from(image.get_pixel(8, 4).0[0]) - i32::from(image.get_pixel(7, 4).0[0]);
        let after =
            i32::from(sharpened.get_pixel(8, 4).0[0]) - i32::from(sharpened.get_pixel(7, 4).0[0]);
        assert!(
            after > before,
            "锐化应增大边缘对比：before={before} after={after}"
        );
        // amount = 0 为 no-op。
        let unchanged = preprocess_image(image.clone(), &[ImagePreprocess::Sharpen { amount: 0 }]);
        assert_eq!(unchanged, image);
    }

    #[test]
    fn equalize_preprocess_stretches_histogram() {
        let image = GrayImage::from_fn(4, 4, |x, _| Luma([if x < 2 { 10 } else { 200 }]));
        let equalized = preprocess_image(image, &[ImagePreprocess::Equalize]);
        assert_eq!(equalized.get_pixel(0, 0).0[0], 0);
        assert_eq!(equalized.get_pixel(3, 0).0[0], 255);
        // 单值图像分母为 0，应原样返回而不是除零/panics。
        let constant = GrayImage::from_pixel(3, 3, Luma([77]));
        let equalized = preprocess_image(constant.clone(), &[ImagePreprocess::Equalize]);
        assert_eq!(equalized, constant);
    }

    #[test]
    fn brightness_preprocess_shifts_and_clamps() {
        let image = GrayImage::from_fn(3, 3, |x, _| Luma([(100 + x * 20) as u8]));
        let brighter =
            preprocess_image(image.clone(), &[ImagePreprocess::Brightness { delta: 10 }]);
        assert_eq!(brighter.get_pixel(0, 0).0[0], 110);
        assert_eq!(brighter.get_pixel(2, 0).0[0], 150);
        let darker = preprocess_image(
            image.clone(),
            &[ImagePreprocess::Brightness { delta: -120 }],
        );
        assert_eq!(darker.get_pixel(0, 0).0[0], 0);
        assert_eq!(darker.get_pixel(2, 0).0[0], 20);
        let maxed = preprocess_image(image, &[ImagePreprocess::Brightness { delta: 200 }]);
        assert_eq!(maxed.get_pixel(0, 0).0[0], 255);
    }

    #[test]
    fn convolve_preprocess_identity_sharp_and_invalid_kernel() {
        let image = GrayImage::from_fn(5, 5, |x, y| Luma([((x * 20 + y * 11) % 256) as u8]));
        let convolve = |kernel: &str| {
            preprocess_image(
                image.clone(),
                &[ImagePreprocess::Convolve {
                    kernel: kernel.to_owned(),
                }],
            )
        };
        // 恒等核。
        assert_eq!(convolve("0,0,0,0,1,0,0,0,0"), image);
        // 无效核文本（数量不是 9 / 含非数字 / 非有限值）→ 文档化 no-op。
        for kernel in ["", "1,2,3", "a,b,c,d,e,f,g,h,i", "1,1,1,1,1,1,1,1,1,1"] {
            assert_eq!(convolve(kernel), image, "无效核 {kernel:?} 应为 no-op");
        }
        // 全 1 核：常数图 10 → 9×10 = 90，验证不归一化。
        let constant = GrayImage::from_pixel(4, 4, Luma([10]));
        let summed = preprocess_image(
            constant,
            &[ImagePreprocess::Convolve {
                kernel: "1,1,1,1,1,1,1,1,1".to_owned(),
            }],
        );
        assert_eq!(summed.get_pixel(0, 0).0[0], 90);
        // 3×3 锐化核在边缘处增大对比。
        let edge = GrayImage::from_fn(6, 6, |x, _| Luma([if x < 3 { 100 } else { 200 }]));
        let convolved = preprocess_image(
            edge.clone(),
            &[ImagePreprocess::Convolve {
                kernel: "0,-1,0,-1,5,-1,0,-1,0".to_owned(),
            }],
        );
        for y in 1..5 {
            let before =
                i32::from(edge.get_pixel(3, y).0[0]) - i32::from(edge.get_pixel(2, y).0[0]);
            let after = i32::from(convolved.get_pixel(3, y).0[0])
                - i32::from(convolved.get_pixel(2, y).0[0]);
            assert!(
                after > before,
                "3×3 锐化核应增大边缘对比：before={before} after={after}"
            );
        }
    }

    #[test]
    fn adaptive_threshold_and_morphology_semantics() {
        // 明暗竖条纹：自适应阈值按局部均值分离亮/暗像素。
        let stripes = GrayImage::from_fn(40, 20, |x, _| {
            Luma([if (x / 2) % 2 == 0 { 20 } else { 220 }])
        });
        let thresholded = preprocess_image(
            stripes,
            &[ImagePreprocess::AdaptiveThreshold {
                block_size: 9,
                c: 0,
            }],
        );
        assert_eq!(thresholded.get_pixel(1, 10).0[0], 0);
        assert_eq!(thresholded.get_pixel(3, 10).0[0], 255);

        // 开运算去掉孤立亮噪点并保留大块区域。
        let mut noisy = GrayImage::from_pixel(9, 9, Luma([0]));
        for y in 2..7 {
            for x in 2..7 {
                noisy.put_pixel(x, y, Luma([200]));
            }
        }
        noisy.put_pixel(0, 0, Luma([255]));
        let opened = preprocess_image(
            noisy,
            &[ImagePreprocess::Morphology {
                mode: MorphMode::Open,
                radius: 1,
            }],
        );
        assert_eq!(opened.get_pixel(0, 0).0[0], 0);
        assert_eq!(opened.get_pixel(4, 4).0[0], 200);

        // 闭运算填充大块中的小孔。
        let mut holed = GrayImage::from_pixel(9, 9, Luma([0]));
        for y in 2..7 {
            for x in 2..7 {
                holed.put_pixel(x, y, Luma([200]));
            }
        }
        holed.put_pixel(4, 4, Luma([0]));
        let closed = preprocess_image(
            holed,
            &[ImagePreprocess::Morphology {
                mode: MorphMode::Close,
                radius: 1,
            }],
        );
        assert_eq!(closed.get_pixel(4, 4).0[0], 200);
    }

    #[test]
    fn new_preprocessors_do_not_panic_on_degenerate_images() {
        let empty = GrayImage::new(0, 0);
        let single = GrayImage::from_pixel(1, 1, Luma([42]));
        let operations = [
            ImagePreprocess::Resize {
                width: 10,
                height: 10,
            },
            ImagePreprocess::Flip {
                mode: FlipMode::Both,
            },
            ImagePreprocess::Rotate { degrees: 90 },
            ImagePreprocess::Rotate { degrees: 123 },
            ImagePreprocess::Invert,
            ImagePreprocess::MedianBlur { radius: 7 },
            ImagePreprocess::Dilate { radius: 7 },
            ImagePreprocess::Erode { radius: 7 },
            ImagePreprocess::Sharpen { amount: 100 },
            ImagePreprocess::Equalize,
            ImagePreprocess::Brightness { delta: -300 },
            ImagePreprocess::Convolve {
                kernel: "0,-1,0,-1,5,-1,0,-1,0".to_owned(),
            },
            ImagePreprocess::AdaptiveThreshold {
                block_size: 15,
                c: 5,
            },
            ImagePreprocess::Morphology {
                mode: MorphMode::Open,
                radius: 7,
            },
        ];
        let processed = preprocess_image(empty, &operations);
        assert_eq!((processed.width(), processed.height()), (0, 0));
        // 1×1 原图先被 Resize 放大到 10×10，其余算子不应 panic。
        let processed = preprocess_image(single.clone(), &operations);
        assert_eq!((processed.width(), processed.height()), (10, 10));
        // 1×1 上各算子仍满足基本语义。
        assert_eq!(
            preprocess_image(single.clone(), &[ImagePreprocess::Invert])
                .get_pixel(0, 0)
                .0[0],
            213
        );
        assert_eq!(
            preprocess_image(single.clone(), &[ImagePreprocess::MedianBlur { radius: 7 }])
                .get_pixel(0, 0)
                .0[0],
            42
        );
        assert_eq!(
            preprocess_image(single, &[ImagePreprocess::Erode { radius: 7 }])
                .get_pixel(0, 0)
                .0[0],
            42
        );
    }

    // ---- 画面输入 / 场景匹配（合成数据，不截屏） ----

    fn unique_pattern(x: u32, y: u32) -> u8 {
        ((x * 37 + y * 17 + x * x / 3 + y * y / 5) % 256) as u8
    }

    fn write_test_png(name: &str, image: &GrayImage) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("kmauto-vision-{name}-{}.png", std::process::id()));
        image
            .save_with_format(&path, image::ImageFormat::Png)
            .unwrap();
        path
    }

    #[test]
    fn load_preprocessed_image_applies_chain() {
        let source = GrayImage::from_fn(8, 8, |x, _| Luma([(x * 20) as u8]));
        let path = write_test_png("load-preprocessed", &source);
        let path_text = path.to_str().unwrap();
        let resized = load_preprocessed_image(
            path_text,
            &[ImagePreprocess::Resize {
                width: 4,
                height: 4,
            }],
        )
        .unwrap();
        assert_eq!((resized.width(), resized.height()), (4, 4));
        let thresholded =
            load_preprocessed_image(path_text, &[ImagePreprocess::Threshold(100)]).unwrap();
        assert_eq!(thresholded.get_pixel(0, 0).0[0], 0);
        assert_eq!(thresholded.get_pixel(7, 0).0[0], 255);
        // 空路径与不可读文件都返回错误而不是 panic。
        assert!(load_preprocessed_image("   ", &[]).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn find_image_in_scene_offsets_by_scene_origin() {
        let template = GrayImage::from_fn(32, 24, |x, y| Luma([unique_pattern(x, y)]));
        let path = write_test_png("scene-template", &template);
        let offset = (40_u32, 30_u32);
        let scene_image = GrayImage::from_fn(200, 150, |x, y| {
            if (offset.0..offset.0 + 32).contains(&x) && (offset.1..offset.1 + 24).contains(&y) {
                Luma([unique_pattern(x - offset.0, y - offset.1)])
            } else {
                Luma([128])
            }
        });
        let scene = GrayScene {
            image: scene_image,
            origin: (100, 50),
        };
        let found = find_image_in_scene(path.to_str().unwrap(), &[], Some(&scene), &[])
            .unwrap()
            .expect("合成场景中应找到模板");
        assert_eq!(found.left, 100 + 40);
        assert_eq!(found.top, 50 + 30);
        assert_eq!(found.right, found.left + 32);
        assert_eq!(found.bottom, found.top + 24);
        assert_eq!(found.x, found.left + 16);
        assert_eq!(found.y, found.top + 12);
        assert!(found.score > 0.99, "像素级一致应得高分：{}", found.score);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn find_image_keeps_legacy_error_and_delegation() {
        // 旧 API 保持原有的空路径错误文案与行为。
        assert_eq!(
            find_image("  ", &[]).unwrap_err(),
            "请先为识图节点选择模板图片"
        );
        let scene = GrayScene {
            image: GrayImage::from_pixel(64, 64, Luma([0])),
            origin: (0, 0),
        };
        let missing = find_image_in_scene(
            "definitely-missing-template-file.png",
            &[],
            Some(&scene),
            &[],
        );
        assert!(missing.is_err());
        // 画面中不存在与模板完全相同的纯色区域。
        let constant = GrayImage::from_pixel(8, 8, Luma([9]));
        let path = write_test_png("constant-template", &constant);
        let found = find_image_in_scene(path.to_str().unwrap(), &[], Some(&scene), &[]).unwrap();
        assert!(found.is_none());
        let _ = std::fs::remove_file(&path);
    }

    /// 性能冒烟测试（默认忽略，手动跑大图计时）：
    /// `cargo test --release -- --ignored --nocapture perf_`
    ///
    /// 只打印耗时并校验输出尺寸，不做时间断言（避免在慢机器/CI 上抖动）。
    /// 参考实现是 O(W×H×(2r+1)) 量级：1080p r=7 约几十毫秒、4K r=7 约数百毫秒
    /// （release，单核；debug 构建约慢一个数量级）。
    #[test]
    #[ignore = "性能基准，手动运行：cargo test --release -- --ignored --nocapture perf_"]
    fn perf_median_and_morphology_on_large_screenshots() {
        use std::time::Instant;
        for (label, width, height) in [("1080p", 1920_u32, 1080_u32), ("4K", 3840, 2160)] {
            let image = GrayImage::from_fn(width, height, |x, y| {
                Luma([((x * 7 + y * 13 + x * x / 11) % 256) as u8])
            });
            for radius in [1_u8, 7] {
                let start = Instant::now();
                let median =
                    preprocess_image(image.clone(), &[ImagePreprocess::MedianBlur { radius }]);
                let median_elapsed = start.elapsed();
                assert_eq!((median.width(), median.height()), (width, height));
                let start = Instant::now();
                let dilate = preprocess_image(image.clone(), &[ImagePreprocess::Dilate { radius }]);
                let dilate_elapsed = start.elapsed();
                let start = Instant::now();
                let erode = preprocess_image(image.clone(), &[ImagePreprocess::Erode { radius }]);
                let erode_elapsed = start.elapsed();
                assert_eq!((dilate.width(), erode.height()), (width, height));
                println!(
                    "{label} r={radius}: median={median_elapsed:?} dilate={dilate_elapsed:?} erode={erode_elapsed:?}"
                );
            }
        }
    }
}
