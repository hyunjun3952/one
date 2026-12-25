use super::*;
use one_core::{Look, SECOND};

fn nothing() -> impl FnMut(usize, &Media, Time) -> Result<Option<Arc<Frame>>> {
    |_, _, _| panic!("no file to decode")
}

fn brightness(project: &Project, renderer: &mut Renderer) -> (u8, usize) {
    let items = renderer.items(project, SECOND / 2, &mut nothing()).unwrap();
    let mut canvas = Canvas::new(
        project.size,
        Colour {
            bt709: true,
            full_range: false,
        },
    );
    let out = renderer.compose(&mut canvas, &items).unwrap();
    let stride = out.stride(0);
    let rows = out.data(0).chunks(stride).take(project.size.1 as usize);
    let pixels: Vec<u8> = rows.flat_map(|r| r[..project.size.0 as usize].to_vec()).collect();
    let max = *pixels.iter().max().unwrap();
    (max, pixels.iter().filter(|&&p| p > 100).count())
}

#[test]
fn a_title_is_drawn_over_black_and_an_adjustment_darkens_it() {
    let mut p = Project::default();
    p.size = (640, 360);
    p.add_title(0, SECOND, Title::default()).unwrap();
    let mut r = Renderer::default();
    let (max, lit) = brightness(&p, &mut r);
    assert!(max > 220 && lit > 200, "{max} {lit}");
    let adjust = p.add_adjustment(0, SECOND).unwrap();
    p.set_look(
        adjust,
        Look {
            exposure: -3.0,
            ..Look::default()
        },
    );
    assert!(brightness(&p, &mut r).0 < 120);
}

/// Fewer layers than before: the pictures kept for the ones gone are let go.
#[test]
fn what_was_kept_for_layers_that_are_gone_is_let_go() {
    let titles = |n: usize| {
        let mut p = Project::default();
        p.size = (320, 180);
        for _ in 0..n {
            let id = p.add_title(0, SECOND, Title::default()).unwrap();
            p.set_look(
                id,
                Look {
                    exposure: -1.0,
                    ..Look::default()
                },
            );
        }
        p
    };
    let mut r = Renderer::default();
    r.items(&titles(3), SECOND / 2, &mut nothing()).unwrap();
    assert_eq!(r.titles.len(), 3);
    r.items(&titles(1), SECOND / 2, &mut nothing()).unwrap();
    assert_eq!(r.titles.keys().copied().collect::<Vec<_>>(), [0]);
    // A layer of another kind in the same place: the title kept there goes too.
    let mut other = Project::default();
    other.add_adjustment(0, SECOND).unwrap();
    r.items(&other, SECOND / 2, &mut nothing()).unwrap();
    assert!(r.titles.is_empty());
}

#[test]
fn moving_an_adjustment_moves_where_its_blur_goes() {
    let mut p = Project::default();
    let adjust = p.add_adjustment(0, SECOND).unwrap();
    p.set_look(
        adjust,
        Look {
            mosaic: 0.5,
            area: [0.1, 0.2, 0.6, 0.5],
            ..Look::default()
        },
    );
    p.set_transform(
        adjust,
        Transform {
            x: 0.2,
            y: -0.1,
            ..Transform::default()
        },
    );
    let items = Renderer::default().items(&p, SECOND / 2, &mut nothing()).unwrap();
    let Item::Adjust { look, .. } = &items[0] else { panic!() };
    let want = [0.3, 0.1, 0.4, 0.6];
    assert!(
        look.area.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6),
        "{:?}",
        look.area
    );
}

#[test]
fn a_nested_title_looks_the_same_and_leaves_the_rest_see_through() {
    let mut p = Project::default();
    p.size = (640, 360);
    let title = p.add_title(0, SECOND, Title::default()).unwrap();
    let mut r = Renderer::default();
    let direct = brightness(&p, &mut r);
    p.nest(&[title]).unwrap();
    let nested = brightness(&p, &mut r);
    assert!(direct.1.abs_diff(nested.1) * 20 < direct.1, "{direct:?} {nested:?}");
    let items = r.items(&p, SECOND / 2, &mut nothing()).unwrap();
    let Item::Picture { frame, .. } = &items[0] else {
        panic!()
    };
    assert_eq!(frame.alpha.as_ref().unwrap()[0], 0);
    assert!(plain(&items).is_none());
}

/// Playback divides a sequence: a big one then has the size a small one has whole, but not its colours.
#[test]
fn a_nested_sequence_of_another_colour_gets_a_canvas_of_its_own() {
    let nested = |size| {
        let mut p = Project::default();
        p.size = size;
        let mut title = Title::default();
        title.style.color = [255, 0, 0];
        let title = p.add_title(0, SECOND, title).unwrap();
        p.nest(&[title]).unwrap();
        p
    };
    let chroma = |r: &mut Renderer, p: &Project, divide| {
        r.divide = divide;
        let items = r.items(p, SECOND / 2, &mut nothing()).unwrap();
        let Item::Picture { frame, .. } = &items[0] else {
            panic!()
        };
        frame.nv12.data(1).to_vec()
    };
    let (small, big) = (nested((640, 360)), nested((1280, 720)));
    let fresh = chroma(&mut Renderer::default(), &big, 2);
    let mut used = Renderer::default();
    chroma(&mut used, &small, 1);
    assert!(chroma(&mut used, &big, 2) == fresh);
}

#[test]
fn an_adjustment_without_its_lut_keeps_the_rest_of_its_look() {
    let mut p = Project::default();
    p.size = (640, 360);
    p.add_title(0, SECOND, Title::default()).unwrap();
    let adjust = p.add_adjustment(0, SECOND).unwrap();
    p.set_look(
        adjust,
        Look {
            exposure: -3.0,
            lut: Some("no-such.cube".into()),
            ..Look::default()
        },
    );
    assert!(brightness(&p, &mut Renderer::default()).0 < 120);
}
