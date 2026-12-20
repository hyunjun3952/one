//! The background removal model, run on the processor by tract. Built with the `matting` feature: tract takes
//! a third of a clean build.
use anyhow::{Context as _, Result, ensure};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use tract_onnx::prelude::*;
type Plan = TypedRunnableModel;
type Ready = ((usize, usize), Result<Arc<Plan>, String>);

/// The model, made ready for one picture size at its first use.
pub struct Modnet {
    graph: InferenceModel,
    plan: OnceLock<Ready>,
}

impl Modnet {
    pub fn load(path: &Path) -> Result<Self> {
        let graph = tract_onnx::onnx()
            .model_for_path(path)
            .map_err(|e| anyhow::anyhow!("{e:#}"))
            .context("배경 제거 모델을 읽을 수 없습니다")?;
        Ok(Self {
            graph,
            plan: OnceLock::new(),
        })
    }

    pub fn run(&self, input: &[f32], (w, h): (usize, usize)) -> Result<Vec<f32>> {
        let (size, plan) = self.plan.get_or_init(|| {
            let plan = (|| {
                let fact = f32::fact([1, 3, h, w]).into();
                self.graph
                    .clone()
                    .with_input_fact(0, fact)?
                    .into_optimized()?
                    .into_runnable()
            })();
            ((w, h), plan.map_err(|e| format!("{e:#}")))
        });
        ensure!(*size == (w, h), "picture size changed during the analysis");
        let plan = plan.clone().map_err(anyhow::Error::msg)?;
        let tensor = Tensor::from_shape(&[1, 3, h, w], input).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let out = plan.run(tvec!(tensor.into())).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let view = out[0]
            .to_plain_array_view::<f32>()
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        Ok(view.iter().copied().collect())
    }
}
