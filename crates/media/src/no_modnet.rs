//! Stands in for the background removal model in a build without the `matting` feature.
use anyhow::{Result, bail};
use std::path::Path;

/// Never made: loading it says why.
pub struct Modnet(());

impl Modnet {
    pub fn load(_: &Path) -> Result<Self> {
        bail!("이 빌드에는 배경 제거가 들어 있지 않습니다")
    }

    pub fn run(&self, _: &[f32], _: (usize, usize)) -> Result<Vec<f32>> {
        unreachable!("never loaded")
    }
}
