//! Motion as pure functions of a clock. Nothing here draws or starts a timer: a caller asks "where is it at time t"
//! and gets the same answer at 60, 144 or 240 frames a second, so an animation is as long on a fast display as on a
//! slow one, and a frame is needed only while something is still moving (`running`).
//!
//! Every function that starts or evaluates a motion takes `animate: bool` and, when it is false, returns the end
//! state at once. The caller passes rustyfiles' Animations setting (with "system" Windows' animation effects).

// Nothing outside the tests draws with these yet: the chart's flow has its own clock (`chart::flow`), and the page
// switch, the rail and the other motions of the design build on this core as their steps land.
#![allow(dead_code)]

pub mod clock;
pub mod ease;
pub mod fade;
pub mod spring;
