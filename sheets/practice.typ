#let mode = sys.inputs.at("mode", default: "capitals")

#let page-width = 157.8mm
#let page-height = 210.4mm
#let edge = 8mm
#let row-width = page-width - 2 * edge
#let guide = 0.35pt + luma(170)
#let faint-guide = (paint: luma(195), thickness: 0.3pt, dash: "dashed")
#let trace-ink = luma(185)
#let copies = 2

#set page(width: page-width, height: page-height, margin: (x: edge, top: edge, bottom: edge + 2mm),
  footer: context align(right, text(size: 6pt, fill: luma(140), counter(page).display("1 / 1", both: true))))
#set text(font: "Andika", size: 8pt)

#let sized(font, edge-name, target, body, style: "normal") = context {
  let probe = measure(text(font: font, style: style, size: 10pt, top-edge: edge-name, bottom-edge: "baseline", body))
  text(font: font, style: style, size: 10pt * (target / probe.height), top-edge: edge-name, bottom-edge: "baseline", fill: trace-ink, body)
}

#let capitals-row(sample, cap-height) = block(width: row-width, height: cap-height, breakable: false, {
  place(line(length: row-width, stroke: guide))
  place(dy: cap-height / 2, line(length: row-width, stroke: faint-guide))
  place(dy: cap-height, line(length: row-width, stroke: guide))
  if sample != none { place(dx: 1mm, sized("Andika", "cap-height", cap-height, sample)) }
})

#let slants(height, spacing, angle) = {
  let run = height / calc.tan(angle)
  for index in range(int(row-width / spacing)) {
    let start = index * spacing
    if start + run <= row-width {
      place(line(start: (start, height), end: (start + run, 0pt), stroke: 0.25pt + luma(215)))
    }
  }
}

#let four-line-row(sample, font, x-height, reach, slant, style) = block(width: row-width, height: x-height + 2 * reach, breakable: false, {
  let height = x-height + 2 * reach
  if slant != none { slants(height, 7mm, slant) }
  place(line(length: row-width, stroke: 0.3pt + luma(205)))
  place(dy: reach, line(length: row-width, stroke: faint-guide))
  place(dy: reach + x-height, line(length: row-width, stroke: guide))
  place(dy: height, line(length: row-width, stroke: 0.3pt + luma(205)))
  if sample != none { place(dx: 1mm, dy: reach, sized(font, "x-height", x-height, sample, style: style)) }
})

#let heading-line(body) = block(above: 5mm, below: 2.5mm, text(size: 9pt, weight: "bold", fill: luma(80), body))

#let exercise(title, sample, row) = block(breakable: false, {
  if title != none { heading-line(title) }
  stack(spacing: 3.5mm, row(sample), ..range(copies).map(_ => row(none)))
})

#let capitals(samples) = samples.map(((title, sample)) => exercise(title, sample, sample => capitals-row(sample, 8mm))).join()
#let lowercase(font, samples, slant: none, style: "normal") = samples.map(((title, sample)) => exercise(title, sample, sample => four-line-row(sample, font, 5mm, 4mm, slant, style))).join()

#let intro(title, body) = {
  text(size: 13pt, weight: "bold", title)
  v(-1mm)
  text(size: 7.5pt, fill: luma(90), body)
}

#if mode == "capitals" {
  intro[Capitals][Trace the grey row, then copy it twice. Keep every letter between the lines, and let the dashed line mark the middle of E, F, H, B and the crossbar of A.]
  capitals((
    ([Straight Lines], [E F H I L T]),
    (none, [A K M N V W X Y Z]),
    ([Curves], [B C D G J O P Q R S U]),
    ([Numbers], [0 1 2 3 4 5 6 7 8 9]),
    ([Measurements], [47 × 100 C24 2.4 M]),
    (none, [PLY 18 MM 2440 × 1220]),
    ([Words], [WAREHOUSE CRATE SLAB]),
    (none, [CASTOR SCREW BRACKET]),
    ([Sentence], [THE QUICK BROWN FOX]),
    (none, [JUMPS OVER THE LAZY DOG]),
  ))
} else if mode == "cursive" {
  intro[Cursive][Trace the grey row, then copy it twice. Small letters fill the space between the dashed line and the baseline, tall letters reach the top line and tails the bottom one. Follow the slant lines so every letter leans the same way.]
  lowercase("Playwrite GB J", slant: 80deg, style: "italic", (
    ([Round Letters], [c a d g q o]),
    ([Down and Up], [i t u w y]),
    ([Humps], [n m h k b p]),
    ([Loops], [e l f]),
    ([Others], [r s v x z j]),
    ([Joins], [an in it on un]),
    (none, [the and ing ion]),
    ([Capitals], [A B C D E F G H I]),
    (none, [J K L M N O P Q R]),
    (none, [S T U V W X Y Z]),
    ([Sentences], [the quick brown fox]),
    (none, [jumps over the lazy dog]),
    (none, [Pack my box with five]),
    (none, [dozen liquor jugs]),
  ))
} else {
  intro[Cyrillic][Trace the grey row, then copy it twice. Print first, then cursive, which joins and changes several shapes: т is written like m, и like u, д with a tail. Ё, Ы and Э are Russian only.]
  lowercase("Andika", (
    ([Print Capitals], [А Б В Г Д Е Ё Ж З И Й]),
    (none, [К Л М Н О П Р С Т У Ф]),
    (none, [Х Ц Ч Ш Щ Ъ Ы Ь Э Ю Я]),
    ([Print Small Letters], [а б в г д е ё ж з и й]),
    (none, [к л м н о п р с т у ф]),
    (none, [х ц ч ш щ ъ ы ь э ю я]),
  ))
  lowercase("Bad Script", slant: 75deg, (
    ([Cursive Small Letters], [а б в г д е ё ж з и й]),
    (none, [к л м н о п р с т у ф]),
    (none, [х ц ч ш щ ъ ы ь э ю я]),
    ([Cursive Capitals], [А Б В Г Д Е Ж З И К Л]),
    (none, [М Н О П Р С Т У Ф Х Ц]),
    (none, [Ч Ш Щ Э Ю Я]),
    ([Russian], [привет спасибо пожалуйста]),
    ([Bulgarian], [здравей благодаря моля]),
    ([Sentence], [съешь же ещё этих мягких]),
    (none, [французских булок]),
  ))
}
