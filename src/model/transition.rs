//! Transitions: their kinds and groups.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TransitionCat {
    Fade,
    Slide,
    Zoom,
    Flip,
    Wipe,
    Shape,
    Pattern,
    Stylized,
}

impl TransitionCat {
    pub const ALL: [TransitionCat; 8] = [
        TransitionCat::Fade,
        TransitionCat::Slide,
        TransitionCat::Zoom,
        TransitionCat::Flip,
        TransitionCat::Wipe,
        TransitionCat::Shape,
        TransitionCat::Pattern,
        TransitionCat::Stylized,
    ];
    pub fn label(self) -> &'static str {
        match self {
            TransitionCat::Fade => "Fade & dip",
            TransitionCat::Slide => "Slide & whip",
            TransitionCat::Zoom => "Zoom & spin",
            TransitionCat::Flip => "3D & flip",
            TransitionCat::Wipe => "Wipes",
            TransitionCat::Shape => "Shapes",
            TransitionCat::Pattern => "Patterns",
            TransitionCat::Stylized => "Stylized",
        }
    }
}

macro_rules! transitions {
    ($($v:ident => $label:expr, $cat:ident;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum TransitionKind { $($v),* }
        impl TransitionKind {
            pub const ALL: &'static [TransitionKind] = &[$(TransitionKind::$v),*];
            pub fn label(self) -> &'static str {
                match self { $(TransitionKind::$v => $label),* }
            }
            pub fn category(self) -> TransitionCat {
                match self { $(TransitionKind::$v => TransitionCat::$cat),* }
            }
        }
    };
}

transitions! {
    Fade => "Fade", Fade;
    FadeBlack => "Fade through black", Fade;
    FadeWhite => "Fade through white", Fade;
    Flash => "Flash", Fade;
    BlurFade => "Blur dissolve", Fade;
    Ghost => "Ghost", Fade;
    Burn => "Light burn", Fade;
    SlideLeft => "Slide left", Slide;
    SlideRight => "Slide right", Slide;
    SlideUp => "Slide up", Slide;
    SlideDown => "Slide down", Slide;
    WhipLeft => "Whip pan left", Slide;
    WhipRight => "Whip pan right", Slide;
    WhipUp => "Whip pan up", Slide;
    WhipDown => "Whip pan down", Slide;
    Drop => "Drop in", Slide;
    Rise => "Rise up", Slide;
    Swap => "Swap", Slide;
    CardSwipe => "Card swipe", Slide;
    Elastic => "Elastic slide", Slide;
    Zoom => "Zoom in", Zoom;
    ZoomOut => "Zoom out", Zoom;
    Pop => "Pop", Zoom;
    ZoomBlur => "Zoom blur", Zoom;
    Spin => "Spin", Zoom;
    Twirl => "Twirl", Zoom;
    ZoomSpin => "Zoom spin", Zoom;
    Spiral => "Spiral", Zoom;
    Roll => "Roll in", Zoom;
    Bounce => "Bounce", Zoom;
    Stretch => "Stretch", Zoom;
    Squeeze => "Squeeze", Zoom;
    Tv => "TV switch", Zoom;
    FlipH => "Flip horizontal", Flip;
    FlipV => "Flip vertical", Flip;
    CardFlip => "Card flip", Flip;
    CubeLeft => "Cube left", Flip;
    CubeRight => "Cube right", Flip;
    CubeUp => "Cube up", Flip;
    CubeDown => "Cube down", Flip;
    Door => "Door", Flip;
    Swing => "Swing", Flip;
    Fold => "Fold up", Flip;
    WipeRight => "Wipe right", Wipe;
    WipeLeft => "Wipe left", Wipe;
    WipeDown => "Wipe down", Wipe;
    WipeUp => "Wipe up", Wipe;
    WipeDiagonal => "Diagonal wipe", Wipe;
    WipeDiagonal2 => "Diagonal wipe (reverse)", Wipe;
    SoftWipeRight => "Gradient wipe right", Wipe;
    SoftWipeLeft => "Gradient wipe left", Wipe;
    SoftWipeDown => "Gradient wipe down", Wipe;
    SoftWipeUp => "Gradient wipe up", Wipe;
    BarnH => "Barn doors", Wipe;
    BarnV => "Barn doors (horizontal)", Wipe;
    Clock => "Clock wipe", Wipe;
    Fan => "Fan", Wipe;
    CircleIris => "Circle grow", Shape;
    CircleClose => "Circle close", Shape;
    BoxIris => "Box", Shape;
    DiamondIris => "Diamond", Shape;
    StarIris => "Star", Shape;
    HeartIris => "Heart", Shape;
    CrossIris => "Plus", Shape;
    TriangleIris => "Triangle", Shape;
    CircleSides => "Circle sides", Shape;
    DiamondSpin => "Diamond spin", Shape;
    BlindsH => "Blinds", Pattern;
    BlindsV => "Blinds (vertical)", Pattern;
    Checker => "Checkerboard", Pattern;
    Stripes => "Diagonal stripes", Pattern;
    Dissolve => "Pixel dissolve", Pattern;
    HexBlocks => "Hex blocks", Pattern;
    Diamonds => "Diamonds", Pattern;
    Dots => "Dots", Pattern;
    Zipper => "Zipper", Pattern;
    Mosaic => "Mosaic", Pattern;
    Rain => "Rain", Pattern;
    Glitch => "Glitch", Stylized;
    RgbSplit => "RGB split", Stylized;
    Pixelate => "Pixelate", Stylized;
    PixelStorm => "Pixel storm", Stylized;
    Snapshot => "Snapshot", Stylized;
    Shake => "Shake", Stylized;
    Strobe => "Strobe", Stylized;
    Static => "Static noise", Stylized;
    Vhs => "VHS", Stylized;
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransitionKind,
    pub duration: f32,
}
