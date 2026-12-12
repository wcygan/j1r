//! Render the real desktop layout into an offscreen texture for visual checks.
//! No screen capture, model connection, external index or window server needed.
use super::*;
use eframe::egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor};

fn save(w: &Window, name: &str) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread().build()?;
    let adapter = rt.block_on(wgpu::Instance::default().request_adapter(&Default::default()))?;
    let (device, queue) =
        rt.block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut renderer = Renderer::new(&device, format, RendererOptions::default());
    let out = &w.result;
    let width = w.size.x as u32;
    let height = w.size.y as u32;
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    for (id, delta) in &out.textures_delta.set {
        renderer.update_texture(&device, &queue, *id, delta);
    }
    let jobs = w.ctx.tessellate(out.shapes.clone(), out.pixels_per_point);
    let screen = ScreenDescriptor {
        size_in_pixels: [width, height],
        pixels_per_point: out.pixels_per_point,
    };
    let mut encoder = device.create_command_encoder(&Default::default());
    let other = renderer.update_buffers(&device, &queue, &mut encoder, &jobs, &screen);
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
            .forget_lifetime();
        renderer.render(&mut pass, &jobs, &screen);
    }
    // Metal requires aligned copies, even for a 790 or 1240 point window.
    let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(stride * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: None,
            },
        },
        size,
    );
    queue.submit(other.into_iter().chain([encoder.finish()]));
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely())?;
    let data = slice.get_mapped_range();
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for row in data.chunks_exact(stride as usize) {
        pixels.extend_from_slice(&row[..(width * 4) as usize]);
    }
    image::save_buffer(
        format!("target/agent-{name}.png"),
        &pixels,
        width,
        height,
        image::ColorType::Rgba8,
    )?;
    Ok(())
}
#[test]
#[ignore = "writes UI previews and needs a GPU"]
fn render_agent() -> Result<()> {
    let mut w = Window::new(1280., 748.)?;
    w.show_connected();
    save(&w, "start")?;
    w.size = vec2(1408., 864.);
    w.example();
    save(&w, "chat")?;
    w.click(&char::from(Icon::Maximize2).to_string());
    w.frame(vec![Event::PointerGone]);
    save(&w, "expanded")?;
    w.click(&char::from(Icon::Minimize2).to_string());
    w.frame(vec![]);
    w.click("View 2 in Jobs");
    w.ready();
    w.frame(vec![Event::PointerGone]);
    save(&w, "shortlist")?;
    w.size = vec2(832., 620.);
    w.frame(vec![]);
    w.frame(vec![]);
    save(&w, "compact")?;
    w.click("2 steps   ·   Code Mode");
    w.frame(vec![]);
    save(&w, "code")?;
    Ok(())
}

#[test]
#[ignore = "writes Daily previews and needs a GPU"]
fn render_daily() -> Result<()> {
    let mut w = Window::new(1280., 748.)?;
    w.key(Key::J, Modifiers::COMMAND);
    w.key(Key::Num5, Modifiers::COMMAND);
    w.daily_ready(false);
    save(&w, "daily-empty")?;
    w.key(Key::J, Modifiers::COMMAND);
    w.daily_example();
    save(&w, "daily-chat")?;
    w.click("Review search");
    w.daily_ready(true);
    save(&w, "daily-review")?;
    w.click("Search settings");
    w.daily_ready(true);
    save(&w, "daily-settings")?;
    w.key(Key::Escape, Modifiers::NONE);
    w.size = vec2(790., 620.);
    w.daily_ready(true);
    save(&w, "daily-review-small")?;
    w.click("Senior Backend Engineer");
    w.ready();
    w.frame(vec![Event::PointerGone]);
    save(&w, "daily-reader-small")?;
    w.click("Back to Daily");
    w.daily_ready(true);
    w.size = vec2(1280., 748.);
    w.daily_ready(true);
    w.click("Start daily search");
    w.daily_ready(false);
    w.app.notice = None;
    w.frame(vec![]);
    save(&w, "daily")?;
    w.size = vec2(832., 620.);
    w.daily_ready(false);
    save(&w, "daily-small")?;
    Ok(())
}

fn trial_window() -> Result<(Window, std::path::PathBuf, usize)> {
    use rusqlite::{Connection, OpenFlags};
    anyhow::ensure!(
        std::env::var("J1R_DAILY_COPY").as_deref() == Ok("yes"),
        "Opt-in only"
    );
    let dir = tempfile::Builder::new()
        .prefix("daily-preview-")
        .tempdir()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
    }
    let path = dir.path().join("preview.db");
    let source = Connection::open_with_flags(
        j1r::store::default_path()?,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    source.execute("VACUUM INTO ?", [path.to_str().unwrap()])?;
    drop(source);
    let db = Store::open(&path)?;
    let profile = db.workspace()?.current.unwrap();
    anyhow::ensure!(profile.profile.trial, "Expected trial profile");
    let before = db.activity()?.len();
    let ctx = Context::default();
    setup(&ctx);
    ctx.style_mut(|s| s.animation_time = 0.);
    let app = Desktop::new(&ctx, path.clone(), db, true)?;
    let mut w = Window {
        app,
        ctx,
        size: vec2(1408., 864.),
        result: FullOutput::default(),
        _dir: dir,
    };
    w.frame(vec![]);
    w.key(Key::Num5, Modifiers::COMMAND);
    w.daily_ready(false);
    anyhow::ensure!(
        w.app.daily.inbox.searches.is_empty(),
        "Expected no saved searches in the original index."
    );
    Ok((w, path, before))
}

#[test]
#[ignore = "Opt-in local conversation on a private trial index copy. Needs a GPU."]
fn trial_search_workspace() -> Result<()> {
    let (mut w, path, before) = trial_window()?;
    w.size = vec2(1240., 748.);
    w.key(Key::J, Modifiers::COMMAND);
    w.ready();
    w.show_connected();
    save(&w, "before-review")?;
    w.click("Review search");
    w.daily_ready(true);
    save(&w, "review-chat")?;
    w.click("Search settings");
    w.daily_ready(true);
    save(&w, "review-drawer")?;
    w.scroll(pos2(210., 540.), -1500.);
    w.point("Prioritize these topics");
    save(&w, "review-keywords")?;
    w.scroll(pos2(210., 540.), 1500.);
    w.size = vec2(790., 620.);
    w.daily_ready(true);
    save(&w, "review-narrow-settings")?;
    w.click("Back to chat");
    w.daily_ready(true);
    save(&w, "review-narrow-chat")?;
    w.size = vec2(1640., 950.);
    w.daily_ready(true);
    w.click("Search settings");
    w.daily_ready(true);
    save(&w, "review-wide")?;
    assert!(w.app.daily.inbox.searches.is_empty());
    assert_eq!(Store::open(&path)?.activity()?.len(), before);
    Ok(())
}

#[test]
#[ignore = "Opt-in trial index copy and GPU. Runs offline."]
fn trial_shortlist_preview() -> Result<()> {
    let (mut w, path, before) = trial_window()?;
    w.click("Use my profile");
    w.daily_ready(true);
    save(&w, "daily-review-trial")?;
    w.click("Start daily search");
    w.daily_ready(false);
    w.app.notice = None;
    w.frame(vec![]);
    save(&w, "daily-trial")?;
    let inbox = &w.app.daily.inbox;
    let search = inbox.search().unwrap();
    let report = &inbox.history[0].report;
    println!(
        "{} role categories · {} checked · {} eligible · {} cached reviews · {} shortlisted",
        search.plan.criteria.roles.len(),
        report.inspected,
        report.qualified,
        report.reviewed,
        report.picks.len()
    );
    println!("Priorities {:?}", search.plan.preferred);
    assert!(
        search.plan.criteria.us && !search.plan.criteria.unknown && search.review_model.is_none()
    );
    assert!(report.picks.len() >= 2);
    for p in &report.picks {
        println!(
            "{} · {} · {:?} · {}",
            p.job.company,
            p.job.title,
            p.review,
            p.reasons.join(" / ")
        );
    }
    w.click("View in Jobs");
    w.ready();
    assert!(w.app.picks.is_some());
    w.click("Save");
    w.daily_ready(false);
    w.click("Back to Daily");
    w.daily_ready(false);
    w.click(&char::from(Icon::ListRestart).to_string());
    w.daily_ready(false);
    w.app.notice = None;
    w.frame(vec![]);
    save(&w, "daily-learning-trial")?;
    let next = &w.app.daily.inbox.history[0].report;
    assert_eq!(next.signals, 1);
    assert!(
        next.picks
            .iter()
            .all(|p| !w.app.daily.inbox.marks.contains_key(&p.job.id))
    );
    assert_eq!(Store::connect(&path)?.activity()?.len(), before);
    Ok(())
}
