//! Triangle AABB BVH (raycast, closest point, AABB overlap).
//!
//! The implementation lives in `forma_core::bvh` so core ops such as `shrinkwrap` can use it;
//! this module re-exports it to keep `forma_print::bvh::*` paths working.

pub use forma_core::bvh::{closest_pt_on_tri, BvhTri, ClosestPointHit, RayHit, TriBvh};
