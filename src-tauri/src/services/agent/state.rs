//! Turn 状态机与单写者回合锁。
//!
//! 状态迁移图：
//! ```text
//! Preparing -> RequestingModel -> ExecutingTools -> RequestingModel (循环)
//! RequestingModel -> Finalizing -> Done
//! 任意状态 -> Failed / Cancelled
//! ```

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnState {
    Preparing,
    RequestingModel,
    ExecutingTools,
    Finalizing,
    Done,
    Failed,
    Cancelled,
}

impl TurnState {
    /// 合法迁移白名单
    pub fn can_transition_to(self, next: TurnState) -> bool {
        use TurnState::*;
        match self {
            Preparing => matches!(next, RequestingModel | Failed | Cancelled),
            RequestingModel => matches!(next, ExecutingTools | Finalizing | Done | Failed | Cancelled),
            ExecutingTools => matches!(next, RequestingModel | Finalizing | Failed | Cancelled),
            Finalizing => matches!(next, Done | Failed | Cancelled),
            Done | Failed | Cancelled => false,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, TurnState::Done | TurnState::Failed | TurnState::Cancelled)
    }
}

/// 回合状态机（纯逻辑，可单测）
#[derive(Debug, Clone)]
pub struct TurnStateMachine {
    state: TurnState,
    pub round: usize,
}

impl TurnStateMachine {
    pub fn new() -> Self {
        Self {
            state: TurnState::Preparing,
            round: 0,
        }
    }

    pub fn state(&self) -> TurnState {
        self.state
    }

    /// 尝试迁移；非法迁移返回 false 并保持原状态
    pub fn transition(&mut self, next: TurnState) -> bool {
        if self.state.can_transition_to(next) {
            self.state = next;
            true
        } else {
            false
        }
    }

    /// 进入新一轮模型请求
    pub fn begin_round(&mut self) -> bool {
        let ok = if self.state == TurnState::Preparing {
            self.transition(TurnState::RequestingModel)
        } else {
            self.transition(TurnState::RequestingModel)
        };
        if ok {
            self.round += 1;
        }
        ok
    }

    /// 请求返回了工具调用
    pub fn tools_requested(&mut self) -> bool {
        self.transition(TurnState::ExecutingTools)
    }

    /// 请求返回最终答复
    pub fn final_answer(&mut self) -> bool {
        if self.state == TurnState::RequestingModel {
            self.transition(TurnState::Finalizing)
        } else {
            true
        }
    }

    pub fn finish(&mut self) {
        if !self.state.is_terminal() {
            if self.state == TurnState::RequestingModel {
                let _ = self.transition(TurnState::Finalizing);
            }
            let _ = self.transition(TurnState::Done);
        }
    }

    pub fn fail(&mut self) {
        if !self.state.is_terminal() {
            let _ = self.transition(TurnState::Failed);
        }
    }

    pub fn cancel(&mut self) {
        if !self.state.is_terminal() {
            let _ = self.transition(TurnState::Cancelled);
        }
    }
}

impl Default for TurnStateMachine {
    fn default() -> Self {
        Self::new()
    }
}

/// 单写者回合锁：同一会话同时只允许一个回合执行。
pub struct TurnGuard {
    conversation_id: i64,
    guards: Arc<Mutex<HashSet<i64>>>,
}

impl TurnGuard {
    pub fn try_acquire(guards: Arc<Mutex<HashSet<i64>>>, conversation_id: i64) -> Option<Self> {
        {
            let mut set = guards.lock().ok()?;
            if set.contains(&conversation_id) {
                return None;
            }
            set.insert(conversation_id);
        }
        Some(Self {
            conversation_id,
            guards,
        })
    }
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = self.guards.lock() {
            set.remove(&self.conversation_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn happy_path_transitions() {
        let mut sm = TurnStateMachine::new();
        assert!(sm.begin_round());
        assert_eq!(sm.state(), TurnState::RequestingModel);
        assert!(sm.tools_requested());
        assert!(sm.begin_round());
        assert!(sm.final_answer());
        sm.finish();
        assert_eq!(sm.state(), TurnState::Done);
        assert!(sm.state().is_terminal());
        assert_eq!(sm.round, 2);
    }

    #[test]
    fn illegal_transitions_blocked() {
        let mut sm = TurnStateMachine::new();
        // Preparing 不能直接 ExecutingTools
        assert!(!sm.transition(TurnState::ExecutingTools));
        assert_eq!(sm.state(), TurnState::Preparing);
        sm.cancel();
        assert_eq!(sm.state(), TurnState::Cancelled);
        // 终态不可迁移
        assert!(!sm.transition(TurnState::RequestingModel));
        assert!(!sm.state().can_transition_to(TurnState::Done));
    }

    #[test]
    fn fail_and_cancel() {
        let mut a = TurnStateMachine::new();
        a.begin_round();
        a.fail();
        assert_eq!(a.state(), TurnState::Failed);
        let mut b = TurnStateMachine::new();
        b.cancel();
        assert_eq!(b.state(), TurnState::Cancelled);
    }

    #[test]
    fn turn_guard_is_single_writer_and_released_on_drop() {
        let guards = Arc::new(Mutex::new(HashSet::new()));
        let g1 = TurnGuard::try_acquire(guards.clone(), 7).expect("首次应拿到锁");
        assert!(TurnGuard::try_acquire(guards.clone(), 7).is_none());
        // 其他会话不受影响
        let g2 = TurnGuard::try_acquire(guards.clone(), 8).expect("其他会话可并发");
        drop(g1);
        assert!(TurnGuard::try_acquire(guards.clone(), 7).is_some());
        drop(g2);
    }
}
