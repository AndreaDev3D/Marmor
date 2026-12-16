//! Triangle AABB BVH (raycast, closest point, AABB overlap).
//!
//! The implementation lives in `marmor_core::bvh` so core ops such as `shrinkwrap` can use it;
//! this module re-exports it to keep `marmor_print::bvh::*` paths working.

pub use marmor_core::bvh::{closest_pt_on_tri, BvhTri, ClosestPointHit, RayHit, TriBvh};
