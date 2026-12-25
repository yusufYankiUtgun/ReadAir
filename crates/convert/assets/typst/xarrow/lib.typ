// Typst 0.15 uyumlu uzayan ok yardımcı işlevi (yerleşik math.stretch kullanır).
#let xarrow(
  sym: sym.arrow.r.long,
  margin: 0.15em,
  width: auto,
  sections: (40%, 60%),
  partial_repeats: true,
  body,
) = {
  let stretched = if width == auto {
    math.stretch(sym)
  } else {
    math.stretch(sym, size: width)
  }
  math.class("relation", math.attach(math.limits(stretched), t: body))
}

#let xarrowDashed = xarrow.with(sym: sym.arrow.r.dashed)
#let xarrowDouble = xarrow.with(sym: sym.arrow.r.double.long)
#let xarrowHook = xarrow.with(sym: sym.arrow.r.hook)
#let xarrowLeftRight = xarrow.with(sym: sym.arrow.l.r)
#let xarrowLeftRightDouble = xarrow.with(sym: sym.arrow.l.r.double)
#let xarrowSquiggly = xarrow.with(sym: sym.arrow.r.squiggly)
#let xarrowTwoHead = xarrow.with(sym: sym.arrow.r.twohead)
