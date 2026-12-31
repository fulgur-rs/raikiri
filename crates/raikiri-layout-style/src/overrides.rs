use crate::{AlignedCalc, Axis, LengthProperty};
use raikiri_style::{
    ComputedLengthPercentageOrAuto as L, ComputedLengthPercentageOrCalc as P,
    property::{ClearValue, OverflowValue},
};
use std::{borrow::Cow, sync::Arc};

/// A length override with an explicit calc owner or resolution tag.
#[derive(Clone, Debug)]
#[doc(hidden)]
pub struct LengthValue<'a> {
    pub(crate) value: Cow<'a, L>,
    pub(crate) payload: Option<&'a AlignedCalc>,
    pub(crate) resolved: bool,
}

/// An invalid override rejected before it reaches a getter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum OverrideError {
    /// A preparation-only source is not a physical override target.
    PreparationOnly,
    /// A computed calc needs a payload rather than an inline expression.
    UnpreparedCalc,
    /// The payload uses another property's range.
    WrongRange,
    /// An already resolved value must be a physical pixel length.
    ResolvedNonPixel,
    /// The property is outside the physical sizing set a local `Style` takes.
    UnsupportedPhysicalSizing,
}
impl std::fmt::Display for OverrideError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid length override: {self:?}")
    }
}
impl std::error::Error for OverrideError {}
impl<'a> LengthValue<'a> {
    pub(crate) fn as_borrowed(&self) -> LengthValue<'_> {
        LengthValue {
            value: Cow::Borrowed(self.value.as_ref()),
            payload: self.payload,
            resolved: self.resolved,
        }
    }

    /// A computed length without a calc payload.
    ///
    /// # Errors
    /// Rejects inline calc expressions. Use the calc constructor for those.
    pub fn computed(value: L) -> Result<Self, OverrideError> {
        if matches!(value, L::Calc(_) | L::Math(_) | L::FitContentOf(P::Calc(_))) {
            return Err(OverrideError::UnpreparedCalc);
        }
        Ok(Self {
            value: Cow::Owned(value),
            payload: None,
            resolved: false,
        })
    }
    /// A calc whose owner is borrowed for the override's lifetime.
    pub fn calc(payload: &'a AlignedCalc) -> Self {
        Self {
            value: Cow::Borrowed(payload.projected()),
            payload: Some(payload),
            resolved: false,
        }
    }
    /// A value already resolved in physical pixels.
    pub const fn resolved(px: f32) -> Self {
        Self {
            value: Cow::Owned(L::Px(px)),
            payload: None,
            resolved: true,
        }
    }
}

/// A sparse override entry; later entries win within each layer.
#[derive(Clone, Debug)]
#[doc(hidden)]
pub struct PropertyOverride<'a>(pub(crate) OverrideKind<'a>);
#[derive(Clone, Debug)]
pub(crate) enum OverrideKind<'a> {
    Length(LengthProperty, LengthValue<'a>),
    AspectRatio(Option<f32>),
    Overflow(Axis, OverflowValue),
    Clear(ClearValue),
    FlexGrow(f32),
    FlexShrink(f32),
    AlignSelf(Option<crate::values::AlignSelf>),
    JustifySelf(Option<crate::values::AlignSelf>),
    /// `align-self` read only for the alignment of an out-of-flow box between
    /// its insets.
    OofAlignSelf(Option<crate::values::AlignSelf>),
    /// `justify-self` read only for the alignment of an out-of-flow box
    /// between its insets.
    OofJustifySelf(Option<crate::values::AlignSelf>),
}
impl<'a> PropertyOverride<'a> {
    pub(crate) fn as_borrowed(&self) -> PropertyOverride<'_> {
        PropertyOverride(match &self.0 {
            OverrideKind::Length(property, value) => {
                OverrideKind::Length(*property, value.as_borrowed())
            }
            other => other.clone(),
        })
    }

    /// Override one physical length property.
    ///
    /// # Errors
    /// Rejects a calc payload whose range differs from the target property.
    /// Also rejects preparation-only logical source slots.
    pub fn length(property: LengthProperty, value: LengthValue<'a>) -> Result<Self, OverrideError> {
        if matches!(
            property,
            LengthProperty::LogicalWidth | LengthProperty::LogicalHeight | LengthProperty::MinBlock
        ) {
            return Err(OverrideError::PreparationOnly);
        }
        if value
            .payload
            .is_some_and(|p| p.non_negative() != property.non_negative())
        {
            return Err(OverrideError::WrongRange);
        }
        Ok(Self(OverrideKind::Length(property, value)))
    }
    /// Override the ratio, including explicitly disabling it.
    pub const fn aspect_ratio(value: Option<f32>) -> Self {
        Self(OverrideKind::AspectRatio(value))
    }
    /// Override physical overflow.
    pub const fn overflow(axis: Axis, value: OverflowValue) -> Self {
        Self(OverrideKind::Overflow(axis, value))
    }
    /// Override clearance for a fragmentation pass.
    pub const fn clear(value: ClearValue) -> Self {
        Self(OverrideKind::Clear(value))
    }
    /// Override flex grow during an intrinsic probe.
    pub const fn flex_grow(value: f32) -> Self {
        Self(OverrideKind::FlexGrow(value))
    }
    /// Override flex shrink during an intrinsic probe.
    pub const fn flex_shrink(value: f32) -> Self {
        Self(OverrideKind::FlexShrink(value))
    }
    /// Override self alignment, including explicit auto.
    pub const fn align_self(value: Option<crate::values::AlignSelf>) -> Self {
        Self(OverrideKind::AlignSelf(value))
    }
    /// Override inline self alignment, including explicit auto.
    pub const fn justify_self(value: Option<crate::values::AlignSelf>) -> Self {
        Self(OverrideKind::JustifySelf(value))
    }
    /// Override `align-self` for the alignment of an out-of-flow box between
    /// its insets only, leaving the alignment of its static position alone.
    pub const fn oof_align_self(value: Option<crate::values::AlignSelf>) -> Self {
        Self(OverrideKind::OofAlignSelf(value))
    }
    /// Override `justify-self` for the alignment of an out-of-flow box between
    /// its insets only (see [`Self::oof_align_self`]).
    pub const fn oof_justify_self(value: Option<crate::values::AlignSelf>) -> Self {
        Self(OverrideKind::OofJustifySelf(value))
    }
}

/// A sparse override that owns any calc payload it introduces.
///
/// Borrowed projections never clone the Arc or allocate while querying.
#[derive(Clone, Debug)]
#[doc(hidden)]
pub struct OwnedPropertyOverride(OwnedOverrideKind);
#[derive(Clone, Debug)]
enum OwnedOverrideKind {
    Inline(PropertyOverride<'static>),
    Length {
        property: LengthProperty,
        value: L,
        payload: Option<Arc<AlignedCalc>>,
        resolved: bool,
    },
}
/// A reversible update of one sparse override property.
///
/// Restoring this token preserves changes to every other property.
#[derive(Debug)]
#[doc(hidden)]
pub struct OwnedOverrideUndo {
    key: OwnedPropertyOverride,
    previous: Option<OwnedPropertyOverride>,
}
impl OwnedOverrideUndo {
    /// Restore only the property captured by this token.
    pub fn restore(self, entries: &mut Vec<OwnedPropertyOverride>) {
        if let Some(previous) = self.previous {
            previous.install(entries);
        } else if let Some(index) = entries
            .iter()
            .position(|entry| self.key.same_property(entry))
        {
            entries.remove(index);
        }
    }
}

impl OwnedPropertyOverride {
    /// Whether this entry replaces just one border width.
    #[inline]
    pub fn is_physical_border(&self) -> bool {
        use LengthProperty::*;
        matches!(
            &self.0,
            OwnedOverrideKind::Length {
                property: BorderTop | BorderRight | BorderBottom | BorderLeft,
                ..
            }
        )
    }

    /// Whether this entry replaces the physical length `property`.
    pub fn overrides_length(&self, property: LengthProperty) -> bool {
        matches!(&self.0, OwnedOverrideKind::Length { property: own, .. } if *own == property)
    }

    /// Replace one property, retaining the previous entry for a later restore.
    pub fn replace_in(&self, entries: &mut Vec<Self>) -> OwnedOverrideUndo {
        let key = self.clone();
        let replacement = self.clone();
        let previous =
            if let Some(entry) = entries.iter_mut().find(|entry| self.same_property(entry)) {
                Some(std::mem::replace(entry, replacement))
            } else {
                entries.push(replacement);
                None
            };
        OwnedOverrideUndo { key, previous }
    }

    /// Override clearance for a fragmentation pass.
    pub const fn clear(value: ClearValue) -> Self {
        Self(OwnedOverrideKind::Inline(PropertyOverride::clear(value)))
    }

    /// Replace the entry for this property, preserving a sparse pass layer.
    pub fn install(self, entries: &mut Vec<Self>) {
        if let Some(previous) = entries.iter_mut().find(|entry| self.same_property(entry)) {
            *previous = self;
        } else {
            entries.push(self);
        }
    }

    fn same_property(&self, other: &Self) -> bool {
        use OverrideKind::*;
        match (self.as_borrowed().0, other.as_borrowed().0) {
            (Length(a, _), Length(b, _)) => a == b,
            (Overflow(a, _), Overflow(b, _)) => a == b,
            (AspectRatio(_), AspectRatio(_))
            | (Clear(_), Clear(_))
            | (FlexGrow(_), FlexGrow(_))
            | (FlexShrink(_), FlexShrink(_))
            | (AlignSelf(_), AlignSelf(_))
            | (JustifySelf(_), JustifySelf(_))
            | (OofAlignSelf(_), OofAlignSelf(_))
            | (OofJustifySelf(_), OofJustifySelf(_)) => true,
            _ => false,
        }
    }

    /// Construct a physical length override, preparing a calc owner if needed.
    /// `resolved` marks values already resolved in physical pixels.
    ///
    /// # Errors
    /// Rejects preparation-only logical slots and non-pixel resolved values.
    pub fn length(
        property: LengthProperty,
        value: L,
        resolved: bool,
    ) -> Result<Self, OverrideError> {
        if resolved && !matches!(value, L::Px(_)) {
            return Err(OverrideError::ResolvedNonPixel);
        }
        let payload = match &value {
            L::Calc(expression) | L::FitContentOf(P::Calc(expression)) => Some(Arc::new(
                AlignedCalc::new(*expression, property.non_negative()),
            )),
            L::Math(expression) => Some(Arc::new(AlignedCalc::new(
                expression.clone(),
                property.non_negative(),
            ))),
            _ => None,
        };
        PropertyOverride::length(
            property,
            LengthValue {
                value: Cow::Borrowed(&value),
                payload: payload.as_deref(),
                resolved,
            },
        )?;
        Ok(Self(OwnedOverrideKind::Length {
            property,
            value,
            payload,
            resolved,
        }))
    }

    /// Borrow a payload owner for retention before an adapter publishes raw handles.
    pub fn calc_owner(&self) -> Option<&Arc<AlignedCalc>> {
        match &self.0 {
            OwnedOverrideKind::Length { payload, .. } => payload.as_ref(),
            OwnedOverrideKind::Inline(_) => None,
        }
    }

    /// Borrow the entry without cloning its payload owner.
    pub fn as_borrowed(&self) -> PropertyOverride<'_> {
        match &self.0 {
            OwnedOverrideKind::Inline(entry) => entry.as_borrowed(),
            OwnedOverrideKind::Length {
                property,
                value,
                payload,
                resolved,
            } => PropertyOverride(OverrideKind::Length(
                *property,
                LengthValue {
                    value: Cow::Borrowed(value),
                    payload: payload.as_deref(),
                    resolved: *resolved,
                },
            )),
        }
    }
    /// Override the ratio, including explicitly disabling it.
    pub const fn aspect_ratio(value: Option<f32>) -> Self {
        Self(OwnedOverrideKind::Inline(PropertyOverride::aspect_ratio(
            value,
        )))
    }
    /// Override physical overflow.
    pub const fn overflow(axis: Axis, value: OverflowValue) -> Self {
        Self(OwnedOverrideKind::Inline(PropertyOverride::overflow(
            axis, value,
        )))
    }
    /// Override flex grow during an intrinsic probe.
    pub const fn flex_grow(value: f32) -> Self {
        Self(OwnedOverrideKind::Inline(PropertyOverride::flex_grow(
            value,
        )))
    }
    /// Override flex shrink during an intrinsic probe.
    pub const fn flex_shrink(value: f32) -> Self {
        Self(OwnedOverrideKind::Inline(PropertyOverride::flex_shrink(
            value,
        )))
    }
    /// Override self alignment, including explicit auto.
    pub const fn align_self(value: Option<crate::values::AlignSelf>) -> Self {
        Self(OwnedOverrideKind::Inline(PropertyOverride::align_self(
            value,
        )))
    }
    /// Override inline self alignment, including explicit auto.
    pub const fn justify_self(value: Option<crate::values::AlignSelf>) -> Self {
        Self(OwnedOverrideKind::Inline(PropertyOverride::justify_self(
            value,
        )))
    }
    /// Override `align-self` for the alignment of an out-of-flow box between
    /// its insets only, leaving the alignment of its static position alone.
    pub const fn oof_align_self(value: Option<crate::values::AlignSelf>) -> Self {
        Self(OwnedOverrideKind::Inline(PropertyOverride::oof_align_self(
            value,
        )))
    }
    /// Override `justify-self` for the alignment of an out-of-flow box between
    /// its insets only (see [`Self::oof_align_self`]).
    pub const fn oof_justify_self(value: Option<crate::values::AlignSelf>) -> Self {
        Self(OwnedOverrideKind::Inline(
            PropertyOverride::oof_justify_self(value),
        ))
    }
}
