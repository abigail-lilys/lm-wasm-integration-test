//! SaveCabinet / LoadCabinet：直接操作 EvalContext 中的真实对象树。
//!
//! CrySirror 语义：
//! - SaveCabinet 对象固定创建在 Screen(0)。
//! - 候选对象来自 back screen（primary ^ 1）的直接根对象。
//! - Act=true：移动不在 Targets 中的对象；Act=false：只移动 Targets 中的对象。
//! - LoadCabinet 对柜子的直接子对象应用相同筛选规则，并移回 back screen。
//! - Cabinet 内部移动只修改 ObjectMeta.parent，不写 PR_PARENT。
//! - 柜子没有直接子对象时删除。

use crate::vm_eval::EvalContext;

#[derive(Debug, Default, Clone)]
pub struct CabinetStore;

impl CabinetStore {
    pub fn new() -> Self {
        Self
    }

    /// 当前柜子的直接子对象；内容始终从真实对象树读取。
    pub fn contents(&self, ctx: &EvalContext, cabinet: &[u8]) -> Vec<Vec<u8>> {
        if !ctx.is_save_cabinet(cabinet) {
            return Vec::new();
        }
        ctx.object_children(cabinet)
    }

    fn selected(name: &[u8], act: bool, targets: &[Vec<u8>]) -> bool {
        let listed = targets.iter().any(|target| target.as_slice() == name);
        if listed {
            !act
        } else {
            act
        }
    }

    pub fn save(
        &mut self,
        ctx: &mut EvalContext,
        cabinet: &[u8],
        act: bool,
        targets: &[Vec<u8>],
    ) -> Result<Vec<Vec<u8>>, String> {
        ctx.ensure_save_cabinet(cabinet);

        let back = ctx.back_screen();
        let candidates = ctx.objects_on_screen(back);
        let mut moved = Vec::new();

        for name in candidates {
            if !Self::selected(&name, act, targets) {
                continue;
            }
            if ctx.move_object_to_parent(&name, cabinet) {
                moved.push(name);
            }
        }

        ctx.delete_empty_save_cabinet(cabinet);
        Ok(moved)
    }

    pub fn load(
        &mut self,
        ctx: &mut EvalContext,
        cabinet: &[u8],
        act: bool,
        targets: &[Vec<u8>],
    ) -> Result<Vec<Vec<u8>>, String> {
        if !ctx.is_save_cabinet(cabinet) {
            return Ok(Vec::new());
        }

        let back = ctx.back_screen();
        let candidates = ctx.object_children(cabinet);
        let mut moved = Vec::new();

        for name in candidates {
            if !Self::selected(&name, act, targets) {
                continue;
            }
            if ctx.move_object_to_screen(&name, back) {
                moved.push(name);
            }
        }

        ctx.delete_empty_save_cabinet(cabinet);
        Ok(moved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm_eval::EvalValue;

    fn ctx_with(objs: &[&[u8]]) -> EvalContext {
        let mut ctx = EvalContext::new();
        for obj in objs {
            ctx.register_object(obj.to_vec());

            // Cabinet 操作处理背面屏幕的直接根对象。
            // PR_PARENT = [1] 对应 primary_screen ^ 1。
            ctx.set_object_property(obj, 1, EvalValue::String(vec![1]));
        }
        ctx
    }

    #[test]
    fn save_moves_back_screen_root_and_load_restores_it() {
        let mut ctx = ctx_with(&[b"a", b"child", b"other"]);
        ctx.set_object_property(b"a", 1, EvalValue::String(vec![1]));
        ctx.set_object_property(b"child", 1, EvalValue::String(b"a".to_vec()));

        let mut store = CabinetStore::new();
        let saved = store
            .save(&mut ctx, b"cab", false, &[b"a".to_vec()])
            .unwrap();

        assert_eq!(saved, vec![b"a".to_vec()]);
        assert!(ctx.is_save_cabinet(b"cab"));
        assert_eq!(store.contents(&ctx, b"cab"), vec![b"a".to_vec()]);
        assert!(ctx.object_in_cabinet(b"a").unwrap());
        assert!(ctx.object_in_cabinet(b"child").unwrap());
        assert!(!ctx.object_in_cabinet(b"other").unwrap());

        let loaded = store
            .load(&mut ctx, b"cab", false, &[b"a".to_vec()])
            .unwrap();
        assert_eq!(loaded, vec![b"a".to_vec()]);
        assert!(!ctx.is_save_cabinet(b"cab"));
        assert!(!ctx.object_in_cabinet(b"a").unwrap());
        assert!(!ctx.object_in_cabinet(b"child").unwrap());

        // Cabinet 移动不伪造 PR_PARENT 写入。
        assert_eq!(
            ctx.get_object_property_explicit(b"a", 1),
            Some(&EvalValue::String(vec![1]))
        );
    }

    #[test]
    fn act_true_saves_all_back_roots_except_targets() {
        let mut ctx = ctx_with(&[b"a", b"b", b"child"]);
        ctx.set_object_property(b"child", 1, EvalValue::String(b"a".to_vec()));

        let mut store = CabinetStore::new();
        let saved = store
            .save(&mut ctx, b"cab", true, &[b"b".to_vec()])
            .unwrap();

        assert_eq!(saved, vec![b"a".to_vec()]);
        assert_eq!(store.contents(&ctx, b"cab"), vec![b"a".to_vec()]);
        assert!(!ctx.object_in_cabinet(b"b").unwrap());
        assert!(ctx.object_in_cabinet(b"child").unwrap());

        // Load Act=true：Targets 中的 a 留在柜里。
        let loaded = store
            .load(&mut ctx, b"cab", true, &[b"a".to_vec()])
            .unwrap();
        assert!(loaded.is_empty());
        assert!(ctx.is_save_cabinet(b"cab"));

        // Load Act=false：只取回列出的 a。
        let loaded = store
            .load(&mut ctx, b"cab", false, &[b"a".to_vec()])
            .unwrap();
        assert_eq!(loaded, vec![b"a".to_vec()]);
        assert!(!ctx.is_save_cabinet(b"cab"));
    }

    #[test]
    fn act_false_moves_only_listed_roots_and_ignores_missing_targets() {
        let mut ctx = ctx_with(&[b"a", b"b"]);
        let mut store = CabinetStore::new();

        let saved = store
            .save(
                &mut ctx,
                b"cab",
                false,
                &[b"missing".to_vec(), b"b".to_vec()],
            )
            .unwrap();

        assert_eq!(saved, vec![b"b".to_vec()]);
        assert!(!ctx.object_in_cabinet(b"a").unwrap());
        assert!(ctx.object_in_cabinet(b"b").unwrap());
    }

    #[test]
    fn only_direct_back_screen_roots_are_moved() {
        let mut ctx = ctx_with(&[b"root", b"child", b"grandchild"]);
        ctx.set_object_property(b"child", 1, EvalValue::String(b"root".to_vec()));
        ctx.set_object_property(b"grandchild", 1, EvalValue::String(b"child".to_vec()));

        let mut store = CabinetStore::new();
        let saved = store.save(&mut ctx, b"cab", true, &[]).unwrap();

        assert_eq!(saved, vec![b"root".to_vec()]);
        assert_eq!(store.contents(&ctx, b"cab"), vec![b"root".to_vec()]);
        assert!(ctx.object_in_cabinet(b"grandchild").unwrap());
    }

    #[test]
    fn empty_cabinet_is_deleted_and_missing_load_is_noop() {
        let mut ctx = ctx_with(&[b"a"]);
        let mut store = CabinetStore::new();

        assert!(store
            .load(&mut ctx, b"missing", true, &[])
            .unwrap()
            .is_empty());
        assert!(store
            .save(&mut ctx, b"empty", false, &[])
            .unwrap()
            .is_empty());
        assert!(!ctx.object_exists(b"empty"));
        assert!(store.contents(&ctx, b"empty").is_empty());
    }

    #[test]
    fn contents_reflects_object_tree_not_a_side_table() {
        let mut ctx = ctx_with(&[b"a", b"b"]);
        let mut store = CabinetStore::new();

        store
            .save(&mut ctx, b"cab", false, &[b"a".to_vec()])
            .unwrap();
        assert_eq!(store.contents(&ctx, b"cab"), vec![b"a".to_vec()]);

        // 直接移动对象后，contents 即时反映变化，不依赖 CabinetStore 状态。
        assert!(ctx.move_object_to_screen(b"a", 1));
        assert!(store.contents(&ctx, b"cab").is_empty());
    }

    #[test]
    fn same_name_visual_object_is_renamed_before_cabinet_creation() {
        let mut ctx = ctx_with(&[b"cab", b"cab_2", b"item"]);
        let mut store = CabinetStore::new();

        store
            .save(&mut ctx, b"cab", false, &[b"item".to_vec()])
            .unwrap();

        assert!(ctx.object_exists(b"cab_3"));
        assert!(ctx.is_save_cabinet(b"cab"));
        assert!(ctx.object_in_cabinet(b"item").unwrap());
    }
}
