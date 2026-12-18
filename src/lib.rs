mod anki;

use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

use anki::{anki_to_fsrs, to_revlog_entry};
use fsrs::{
    check_and_fill_parameters as check_fsrs_parameters,
    compute_parameters as compute_fsrs_parameters, CombinedProgressState, ComputeParametersInput,
    ComputeParametersVersion, FSRSItem, FSRSReview, MemoryState, ModelVersion as FsrsModelVersion,
    TrainingConfig as FsrsTrainingConfig, DEFAULT_PARAMETERS, FSRS, FSRS6_DEFAULT_PARAMETERS,
};
#[cfg(debug_assertions)]
use log::{info, warn};
use wasm_bindgen::prelude::*;
pub use wasm_bindgen_rayon::init_thread_pool;

/// The FSRS algorithm version.
#[wasm_bindgen]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelVersion {
    Fsrs6 = 6,
    Fsrs7 = 7,
}

impl From<FsrsModelVersion> for ModelVersion {
    fn from(version: FsrsModelVersion) -> Self {
        match version {
            FsrsModelVersion::Fsrs6 => Self::Fsrs6,
            FsrsModelVersion::Fsrs7 => Self::Fsrs7,
        }
    }
}

impl From<ModelVersion> for ComputeParametersVersion {
    fn from(version: ModelVersion) -> Self {
        match version {
            ModelVersion::Fsrs6 => Self::Fsrs6,
            ModelVersion::Fsrs7 => Self::Fsrs7,
        }
    }
}

#[wasm_bindgen]
#[derive(Debug, Clone, Default)]
pub struct TrainingConfig {
    config: FsrsTrainingConfig,
}

#[wasm_bindgen]
impl TrainingConfig {
    /// `numEpochs` and `learningRate` default to 0, which means the trained model version's default.
    #[wasm_bindgen(constructor)]
    pub fn new() -> TrainingConfig {
        Self::default()
    }

    #[wasm_bindgen(js_name = withValues)]
    pub fn with_values(
        num_epochs: usize,
        batch_size: usize,
        seed: u64,
        learning_rate: f64,
        max_seq_len: usize,
        gamma: f64,
    ) -> TrainingConfig {
        let config = Self {
            config: FsrsTrainingConfig {
                num_epochs,
                batch_size,
                seed,
                learning_rate,
                max_seq_len,
                gamma,
            },
        };
        config.assert_valid();
        config
    }

    /// 0 means the trained model version's default (FSRS-7: 9, FSRS-6: 5).
    #[wasm_bindgen(getter, js_name = numEpochs)]
    pub fn num_epochs(&self) -> usize {
        self.config.num_epochs
    }

    #[wasm_bindgen(setter, js_name = numEpochs)]
    pub fn set_num_epochs(&mut self, value: usize) {
        self.config.num_epochs = value;
    }

    #[wasm_bindgen(getter, js_name = batchSize)]
    pub fn batch_size(&self) -> usize {
        self.config.batch_size
    }

    #[wasm_bindgen(setter, js_name = batchSize)]
    pub fn set_batch_size(&mut self, value: usize) {
        assert!(value > 0, "batchSize must be greater than 0");
        self.config.batch_size = value;
    }

    #[wasm_bindgen(getter)]
    pub fn seed(&self) -> u64 {
        self.config.seed
    }

    #[wasm_bindgen(setter)]
    pub fn set_seed(&mut self, value: u64) {
        self.config.seed = value;
    }

    /// 0 means the trained model version's default (FSRS-7: 0.0118, FSRS-6: 0.04).
    #[wasm_bindgen(getter, js_name = learningRate)]
    pub fn learning_rate(&self) -> f64 {
        self.config.learning_rate
    }

    #[wasm_bindgen(setter, js_name = learningRate)]
    pub fn set_learning_rate(&mut self, value: f64) {
        assert!(value.is_finite(), "learningRate must be finite");
        self.config.learning_rate = value;
    }

    #[wasm_bindgen(getter, js_name = maxSeqLen)]
    pub fn max_seq_len(&self) -> usize {
        self.config.max_seq_len
    }

    #[wasm_bindgen(setter, js_name = maxSeqLen)]
    pub fn set_max_seq_len(&mut self, value: usize) {
        self.config.max_seq_len = value;
    }

    #[wasm_bindgen(getter)]
    pub fn gamma(&self) -> f64 {
        self.config.gamma
    }

    #[wasm_bindgen(setter)]
    pub fn set_gamma(&mut self, value: f64) {
        assert!(value.is_finite(), "gamma must be finite");
        self.config.gamma = value;
    }
}

impl TrainingConfig {
    fn assert_valid(&self) {
        assert!(
            self.config.batch_size > 0
                && self.config.learning_rate.is_finite()
                && self.config.gamma.is_finite(),
            "batchSize must be greater than 0, and learningRate and gamma must be finite",
        );
    }

    fn as_fsrs(&self) -> FsrsTrainingConfig {
        self.assert_valid();
        self.config
    }
}

#[wasm_bindgen]
#[derive(Debug, Clone)]
pub struct Progress {
    counters: Arc<[AtomicU32; 2]>,
}

#[wasm_bindgen]
impl Progress {
    // The progress vec is length 2. Grep 2291AF52-BEE4-4D54-BAD0-6492DFE368D8
    pub fn new() -> Progress {
        Self {
            counters: Arc::new([AtomicU32::new(0), AtomicU32::new(0)]),
        }
    }

    /// Returns another handle to the same counters. Training consumes the handle it receives.
    #[wasm_bindgen(js_name = clone)]
    pub fn clone_handle(&self) -> Progress {
        self.clone()
    }

    /// Points to [items_processed, items_total] while a handle to these counters is alive.
    pub fn pointer(&self) -> *const u32 {
        self.counters.as_ptr().cast()
    }
}

impl Default for Progress {
    fn default() -> Self {
        Self::new()
    }
}

/// FSRS-7 default parameters (34 values).
#[wasm_bindgen(js_name = DEFAULT_PARAMETERS)]
pub fn default_parameters() -> Vec<f32> {
    DEFAULT_PARAMETERS.to_vec()
}

/// FSRS-6 default parameters (21 values).
#[wasm_bindgen(js_name = FSRS6_DEFAULT_PARAMETERS)]
pub fn fsrs6_default_parameters() -> Vec<f32> {
    FSRS6_DEFAULT_PARAMETERS.to_vec()
}

#[wasm_bindgen(js_name = checkAndFillParameters)]
pub fn check_and_fill_parameters(parameters: Option<Vec<f32>>) -> Vec<f32> {
    check_fsrs_parameters(parameters.as_deref().unwrap_or(&[])).unwrap()
}

fn copy_progress(
    progress: &Arc<Mutex<CombinedProgressState>>,
    counters: &Arc<[AtomicU32; 2]>,
    force_total: bool,
) {
    let progress = progress.lock().unwrap();
    let current = progress.current() as u32;
    let total = progress.total() as u32;
    counters[0].store(current, Ordering::Release);
    if force_total || counters[1].load(Ordering::Acquire) == 0 {
        counters[1].store(total, Ordering::Release);
    }
}

#[wasm_bindgen(js_name = Fsrs)]
pub struct FSRSwasm {
    model: FSRS,
}

impl Default for FSRSwasm {
    fn default() -> Self {
        Self::new(None)
    }
}

#[wasm_bindgen(js_class = Fsrs)]
impl FSRSwasm {
    #[cfg_attr(target_family = "wasm", wasm_bindgen(constructor))]
    pub fn new(parameters: Option<Vec<f32>>) -> Self {
        let model = FSRS::new(parameters.as_deref().unwrap_or(&[])).unwrap();
        Self { model }
    }

    /// The algorithm version of the current parameters: 34 parameters are FSRS-7, 17/19/21 are FSRS-6.
    #[wasm_bindgen(getter)]
    pub fn version(&self) -> ModelVersion {
        self.model.version().into()
    }

    /// `minute_offset` should be the `user's timezone offset from UTC` minus `Anki's "next day starts at"`, in minutes.
    /// FSRS-6 uses it to count whole local days between reviews; FSRS-7 uses fractional days between review timestamps.
    /// `model_version` selects the version to train and defaults to the current model's `version`.
    /// `enable_sched_penalties` enables FSRS-7 schedule penalties and defaults to false.
    #[wasm_bindgen(js_name = computeParametersAnki)]
    #[allow(clippy::too_many_arguments)]
    pub fn compute_parameters_anki(
        &mut self,
        minute_offset: i32,
        cids: &[i64],
        eases: &[u8],
        ids: &[i64],
        types: &[u8],
        progress: Option<Progress>,
        enable_short_term: bool,
        num_relearning_steps: Option<usize>,
        training_config: Option<TrainingConfig>,
        model_version: Option<ModelVersion>,
        enable_sched_penalties: Option<bool>,
    ) -> Vec<f32> {
        let model_version = model_version.unwrap_or_else(|| self.version());
        let revlog_entries = to_revlog_entry(cids, eases, ids, types);
        let items = anki_to_fsrs(
            revlog_entries,
            minute_offset,
            model_version == ModelVersion::Fsrs7,
        );
        self.train_and_set_parameters(
            items,
            progress,
            enable_short_term,
            None,
            num_relearning_steps,
            training_config,
            model_version,
            enable_sched_penalties,
        )
    }

    /// `delta_ts`: elapsed days may be fractional; FSRS-6 rounds them to whole days, FSRS-7 keeps the fraction.
    /// `model_version` selects the version to train and defaults to the current model's `version`.
    /// `enable_sched_penalties` enables FSRS-7 schedule penalties and defaults to false.
    #[wasm_bindgen(js_name = computeParameters)]
    #[allow(clippy::too_many_arguments)]
    pub fn compute_parameters(
        &mut self,
        ratings: &[u32],
        delta_ts: &[f32],
        lengths: &[u32],
        progress: Option<Progress>,
        enable_short_term: bool,
        card_ids: Option<Vec<i64>>,
        num_relearning_steps: Option<usize>,
        training_config: Option<TrainingConfig>,
        model_version: Option<ModelVersion>,
        enable_sched_penalties: Option<bool>,
    ) -> Vec<f32> {
        let items = Self::to_fsrs_items(ratings, delta_ts, lengths);
        self.train_and_set_parameters(
            items,
            progress,
            enable_short_term,
            card_ids,
            num_relearning_steps,
            training_config,
            model_version.unwrap_or_else(|| self.version()),
            enable_sched_penalties,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn train_and_set_parameters(
        &mut self,
        items: Vec<FSRSItem>,
        progress: Option<Progress>,
        enable_short_term: bool,
        card_ids: Option<Vec<i64>>,
        num_relearning_steps: Option<usize>,
        training_config: Option<TrainingConfig>,
        model_version: ModelVersion,
        enable_sched_penalties: Option<bool>,
    ) -> Vec<f32> {
        #[cfg(debug_assertions)]
        warn!("You're training with a debug build... this is going to take a *long* time.");

        let fsrs_progress = CombinedProgressState::new_shared();
        let counters = progress.map(|progress| progress.counters);
        let monitor_done = Arc::new(AtomicBool::new(false));

        if let Some(counters) = counters.clone() {
            let fsrs_progress = fsrs_progress.clone();
            let monitor_done = monitor_done.clone();
            rayon::spawn(move || {
                while !monitor_done.load(Ordering::Acquire) {
                    copy_progress(&fsrs_progress, &counters, false);
                    std::thread::sleep(Duration::from_millis(50));
                }
                copy_progress(&fsrs_progress, &counters, true);
            });
        }

        let parameters = compute_fsrs_parameters(ComputeParametersInput {
            train_set: items,
            card_ids,
            progress: Some(fsrs_progress.clone()),
            enable_short_term,
            enable_sched_penalties: enable_sched_penalties.unwrap_or(false),
            model_version: model_version.into(),
            num_relearning_steps,
            training_config: training_config.map(|config| config.as_fsrs()),
        })
        .unwrap();
        monitor_done.store(true, Ordering::Release);
        if let Some(counters) = &counters {
            copy_progress(&fsrs_progress, counters, true);
        }

        self.model = FSRS::new(&parameters).unwrap();
        parameters
    }

    #[wasm_bindgen(js_name = memoryState)]
    /// `delta_ts`: elapsed days may be fractional; FSRS-6 rounds them to whole days, FSRS-7 keeps the fraction.
    /// `starting_state` is `[stability, difficulty]` or `[stability, difficulty, stabilityFast]`.
    /// Returns an array of 3 elements: `[stability, difficulty, stabilityFast]`
    pub fn memory_state(
        &self,
        ratings: &[u32],
        delta_ts: &[f32],
        starting_state: Option<Vec<f32>>,
    ) -> Vec<f32> {
        assert!(
            ratings.len() == delta_ts.len(),
            "`ratings` has {} elements and `delta_ts` has {} elements, but they should be equal in size.",
            ratings.len(),
            delta_ts.len(),
        );
        let item = FSRSItem {
            reviews: ratings
                .iter()
                .zip(delta_ts)
                .map(|(rating, delta_t)| FSRSReview {
                    rating: *rating,
                    delta_t: *delta_t,
                })
                .collect(),
        };
        self._memory_state(item, Self::to_optional_memory_state(starting_state))
    }

    fn _memory_state(&self, item: FSRSItem, starting_state: Option<MemoryState>) -> Vec<f32> {
        let state = self.model.memory_state(item, starting_state).unwrap();
        vec![state.stability, state.difficulty, state.stability_fast]
    }

    #[wasm_bindgen(js_name = memoryStateFromSm2)]
    /// Returns an array of 3 elements: `[stability, difficulty, stabilityFast]`
    pub fn memory_state_from_sm2(
        &self,
        ease_factor: f32,
        interval: f32,
        sm2_retention: f32,
    ) -> Vec<f32> {
        let state = self
            .model
            .memory_state_from_sm2(ease_factor, interval, sm2_retention)
            .unwrap();
        vec![state.stability, state.difficulty, state.stability_fast]
    }

    #[wasm_bindgen(js_name = memoryStateBatch)]
    /// `delta_ts`: elapsed days may be fractional; FSRS-6 rounds them to whole days, FSRS-7 keeps the fraction.
    /// `starting_states` is a flat array with 2 (`[stability, difficulty]`) or
    /// 3 (`[stability, difficulty, stabilityFast]`) elements per item; an all-NaN item means no starting state.
    pub fn memory_state_batch(
        &self,
        ratings: &[u32],
        delta_ts: &[f32],
        lengths: &[u32],
        starting_states: Option<Vec<f32>>,
    ) -> JsValue {
        let items = Self::to_fsrs_items(ratings, delta_ts, lengths);
        let starting_states = Self::to_optional_memory_states(starting_states, items.len());
        let states = self
            .model
            .memory_state_batch(items, starting_states)
            .unwrap();
        serde_wasm_bindgen::to_value(&states).unwrap()
    }

    #[wasm_bindgen(js_name = historicalMemoryStates)]
    /// `delta_ts`: elapsed days may be fractional; FSRS-6 rounds them to whole days, FSRS-7 keeps the fraction.
    /// `starting_state` has the same format as in `memoryState`.
    pub fn historical_memory_states(
        &self,
        ratings: &[u32],
        delta_ts: &[f32],
        starting_state: Option<Vec<f32>>,
    ) -> JsValue {
        assert!(
            ratings.len() == delta_ts.len(),
            "`ratings` has {} elements and `delta_ts` has {} elements, but they should be equal in size.",
            ratings.len(),
            delta_ts.len(),
        );
        let item = FSRSItem {
            reviews: ratings
                .iter()
                .zip(delta_ts)
                .map(|(rating, delta_t)| FSRSReview {
                    rating: *rating,
                    delta_t: *delta_t,
                })
                .collect(),
        };
        let states = self
            .model
            .historical_memory_states(item, Self::to_optional_memory_state(starting_state))
            .unwrap();
        serde_wasm_bindgen::to_value(&states).unwrap()
    }

    #[wasm_bindgen(js_name = historicalMemoryStateBatch)]
    /// `delta_ts`: elapsed days may be fractional; FSRS-6 rounds them to whole days, FSRS-7 keeps the fraction.
    /// `starting_states` has the same format as in `memoryStateBatch`.
    pub fn historical_memory_state_batch(
        &self,
        ratings: &[u32],
        delta_ts: &[f32],
        lengths: &[u32],
        starting_states: Option<Vec<f32>>,
    ) -> JsValue {
        let items = Self::to_fsrs_items(ratings, delta_ts, lengths);
        let starting_states = starting_states
            .map(|states| Self::to_optional_memory_states(Some(states), items.len()));
        let states = self
            .model
            .historical_memory_state_batch(items, starting_states)
            .unwrap();
        serde_wasm_bindgen::to_value(&states).unwrap()
    }

    #[wasm_bindgen(js_name = memoryStateAnki)]
    /// `minute_offset` should be the `user's timezone offset from UTC` minus `Anki's "next day starts at"`, in minutes.
    /// FSRS-6 uses it to count whole local days between reviews; FSRS-7 uses fractional days between review timestamps.
    /// Returns an array of 3 elements: `[stability, difficulty, stabilityFast]`
    pub fn memory_state_anki(
        &self,
        minute_offset: i32,
        cids: &mut [i64],
        eases: &[u8],
        ids: &[i64],
        types: &[u8],
    ) -> Option<Vec<f32>> {
        // https://www.reddit.com/r/rust/comments/b4cxrj/how_to_count_number_of_unique_items_in_an_array/ej8kp2y/
        cids.sort();
        let len = if cids.is_empty() {
            0
        } else {
            1 + cids.windows(2).filter(|win| win[0] != win[1]).count()
        };
        assert_eq!(len, 1, "Expected 1 card, but was given {len}");

        let revlog_entries = to_revlog_entry(cids, eases, ids, types);
        anki_to_fsrs(
            revlog_entries,
            minute_offset,
            self.version() == ModelVersion::Fsrs7,
        )
        .pop()
        .map(|item| self._memory_state(item, None))
    }

    /// Reschedule from the state returned by `memoryState`. FSRS-7 requires
    /// [stability, difficulty, stabilityFast]. FSRS-6 also accepts [stability, difficulty].
    /// `desired_retention` must be strictly between 0 and 1.
    #[wasm_bindgen(js_name = nextIntervalForState)]
    pub fn next_interval_for_state(
        &self,
        memory_state: &[f32],
        desired_retention: f32,
    ) -> Result<f32, JsError> {
        Self::validate_retention(desired_retention)?;
        let state = self.scheduling_state(memory_state)?;
        Ok(self.model.next_interval_for_state(state, desired_retention))
    }

    #[wasm_bindgen(js_name = nextStates)]
    /// `days_elapsed`: elapsed days may be fractional; FSRS-6 rounds them to whole days, FSRS-7 keeps the fraction.
    /// Pass the same state as `nextIntervalForState`, or `undefined` for a new card.
    /// `desired_retention` must be strictly between 0 and 1.
    pub fn next_states(
        &self,
        memory_state: Option<Vec<f32>>,
        desired_retention: f32,
        days_elapsed: f32,
    ) -> Result<JsValue, JsError> {
        Self::validate_retention(desired_retention)?;
        let current_memory_state = memory_state
            .as_deref()
            .map(|state| self.scheduling_state(state))
            .transpose()?;
        let next_states = self.model.next_states_with_elapsed_days(
            current_memory_state,
            desired_retention,
            days_elapsed,
        )?;
        Ok(serde_wasm_bindgen::to_value(&next_states)?)
    }

    fn validate_retention(retention: f32) -> Result<(), JsError> {
        if retention > 0.0 && retention < 1.0 {
            Ok(())
        } else {
            Err(JsError::new("desired_retention must be in (0, 1)"))
        }
    }

    fn scheduling_state(&self, state: &[f32]) -> Result<MemoryState, JsError> {
        if !state.iter().all(|value| value.is_finite()) {
            return Err(JsError::new("Memory state values must be finite"));
        }
        match (self.version(), state.len()) {
            (_, 3) | (ModelVersion::Fsrs6, 2) => Ok(Self::to_memory_state(state)),
            (ModelVersion::Fsrs7, _) => Err(JsError::new(
                "FSRS-7 requires [stability, difficulty, stabilityFast]",
            )),
            (ModelVersion::Fsrs6, _) => Err(JsError::new(
                "FSRS-6 requires a memory state with 2 or 3 values",
            )),
        }
    }

    // Deserialization is done here.
    // An example serialization is done at `./sandbox/src/testSerialization.ts`.
    fn to_fsrs_items(ratings: &[u32], delta_ts: &[f32], lengths: &[u32]) -> Vec<FSRSItem> {
        assert!(
            ratings.len() == delta_ts.len(),
            "`ratings` has {} elements and `delta_ts` has {} elements, but they should be equal.",
            ratings.len(),
            delta_ts.len(),
        );
        let mut start = 0;
        lengths
            .iter()
            .map(|length| {
                let end = start + *length as usize;
                let ratings = &ratings[start..end];
                let delta_ts = &delta_ts[start..end];
                start = end;
                FSRSItem {
                    reviews: ratings
                        .iter()
                        .zip(delta_ts)
                        .map(|(rating, delta_t)| FSRSReview {
                            rating: *rating,
                            delta_t: *delta_t,
                        })
                        .collect(),
                }
            })
            .collect::<Vec<_>>()
    }

    // Legacy two-value starting states approximate stabilityFast with stability.
    fn to_memory_state(state: &[f32]) -> MemoryState {
        match *state {
            [stability, difficulty] => MemoryState {
                stability,
                difficulty,
                stability_fast: stability,
            },
            [stability, difficulty, stability_fast] => MemoryState {
                stability,
                difficulty,
                stability_fast,
            },
            _ => panic!(
                "A memory state must contain 2 or 3 elements: [stability, difficulty] or [stability, difficulty, stabilityFast], but has {}",
                state.len(),
            ),
        }
    }

    fn to_optional_memory_state(state: Option<Vec<f32>>) -> Option<MemoryState> {
        state.map(|state| Self::to_memory_state(&state))
    }

    fn to_optional_memory_states(
        states: Option<Vec<f32>>,
        item_count: usize,
    ) -> Vec<Option<MemoryState>> {
        match states {
            None => vec![None; item_count],
            Some(states) => {
                let stride = if states.len() == item_count * 3 { 3 } else { 2 };
                assert_eq!(
                    states.len(),
                    item_count * stride,
                    "Starting states must contain 2 or 3 elements per item: [stability, difficulty] or [stability, difficulty, stabilityFast]",
                );
                states
                    .chunks_exact(stride)
                    .map(|state| {
                        if state.iter().all(|value| value.is_nan()) {
                            None
                        } else {
                            Some(Self::to_memory_state(state))
                        }
                    })
                    .collect()
            }
        }
    }

    #[wasm_bindgen(js_name = testSerialization)]
    #[cfg(debug_assertions)] // only include this "test" in debug builds
    pub fn test_serialization(ratings: &[u32], delta_ts: &[f32], lengths: &[u32]) {
        let actual = Self::to_fsrs_items(ratings, delta_ts, lengths);
        let expected = vec![
            FSRSItem {
                reviews: vec![
                    FSRSReview {
                        rating: 4,
                        delta_t: 0.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 5.0,
                    },
                ],
            },
            FSRSItem {
                reviews: vec![
                    FSRSReview {
                        rating: 4,
                        delta_t: 0.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 5.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 11.0,
                    },
                ],
            },
            FSRSItem {
                reviews: vec![
                    FSRSReview {
                        rating: 4,
                        delta_t: 0.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 2.0,
                    },
                ],
            },
            FSRSItem {
                reviews: vec![
                    FSRSReview {
                        rating: 4,
                        delta_t: 0.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 2.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 6.0,
                    },
                ],
            },
            FSRSItem {
                reviews: vec![
                    FSRSReview {
                        rating: 4,
                        delta_t: 0.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 2.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 6.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 16.0,
                    },
                ],
            },
            FSRSItem {
                reviews: vec![
                    FSRSReview {
                        rating: 4,
                        delta_t: 0.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 2.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 6.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 16.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 39.0,
                    },
                ],
            },
            FSRSItem {
                reviews: vec![
                    FSRSReview {
                        rating: 1,
                        delta_t: 0.0,
                    },
                    FSRSReview {
                        rating: 1,
                        delta_t: 1.0,
                    },
                ],
            },
            FSRSItem {
                reviews: vec![
                    FSRSReview {
                        rating: 1,
                        delta_t: 0.0,
                    },
                    FSRSReview {
                        rating: 1,
                        delta_t: 1.0,
                    },
                    FSRSReview {
                        rating: 3,
                        delta_t: 1.0,
                    },
                ],
            },
        ];
        assert_eq!(expected, actual);
        info!("Test passed!");
    }
}

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    console_log::init().expect("Error initializing logger");
}
