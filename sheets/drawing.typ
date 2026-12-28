#let scale = int(sys.inputs.at("scale", default: "20"))
#let square = 5mm
#let real-per-square-millimetres = 5 * scale
#let squares-per-metre = 1000 / real-per-square-millimetres
#let major-every = if calc.fract(squares-per-metre) == 0 and squares-per-metre <= 10 {
  int(squares-per-metre)
} else { 10 }
#let major-real-metres = major-every * real-per-square-millimetres / 1000

#let page-width = 157.8mm
#let page-height = 210.4mm
#let edge = 6mm
#let columns = 29
#let rows = 36
#let grid-width = columns * square
#let grid-height = rows * square
#let label = text.with(size: 6pt, fill: luma(120), font: "Andika")
#let field-name = text.with(size: 6.5pt, fill: luma(110), font: "Andika")

#set page(width: page-width, height: page-height, margin: 0pt)
#set text(font: "Andika", size: 8pt)

#let drawing-grid = {
  for column in range(columns + 1) {
    let major = calc.rem(column, major-every) == 0
    place(dx: column * square, line(
      angle: 90deg,
      length: grid-height,
      stroke: if major { 0.6pt + luma(150) } else { 0.25pt + luma(205) },
    ))
    if major {
      place(dx: column * square - 2mm, dy: -3.5mm, label[#calc.round(column / major-every * major-real-metres, digits: 2) m])
    }
  }
  for row in range(rows + 1) {
    let major = calc.rem(row, major-every) == 0
    place(dy: row * square, line(
      length: grid-width,
      stroke: if major { 0.6pt + luma(150) } else { 0.25pt + luma(205) },
    ))
  }
}

#let field(name, width) = box(width: width, height: 9mm, inset: (x: 1.5mm, y: 1.2mm), stroke: 0.4pt + luma(150))[
  #field-name(name)
]

#let scale-bar = {
  let segment = major-every * square / 2
  box(width: 61.8mm, height: 9mm, inset: (x: 1.5mm, y: 1.2mm), stroke: 0.4pt + luma(150))[
    #field-name[Scale 1:#scale, 1 square = #real-per-square-millimetres mm]
    #v(-1mm)
    #for index in range(2) {
      box(width: segment, height: 1.6mm, fill: if index == 0 { luma(60) } else { white }, stroke: 0.4pt + luma(60))
    }
    #h(1mm) #label[#calc.round(major-real-metres, digits: 2) m]
  ]
}

#place(dx: edge + 2mm, dy: edge + 4mm, drawing-grid)
#place(dx: edge, dy: page-height - edge - 9mm, stack(dir: ltr, spacing: 0pt,
  field("Drawing", 58mm),
  field("Date", 26mm),
  scale-bar,
))

#pagebreak()

#let rows-of-materials = 18
#let material-columns = (38mm, 26mm, 20mm, 14mm, 47mm)
#set page(margin: (x: edge, top: edge + 2mm, bottom: edge))
#text(size: 13pt, weight: "bold")[Materials]
#h(1fr)
#field-name[Drawing: #box(width: 60mm, line(length: 100%, stroke: 0.4pt + luma(150)))]
#v(3mm)
#table(
  columns: material-columns,
  rows: (7mm,) + (8.6mm,) * rows-of-materials,
  stroke: 0.4pt + luma(170),
  inset: (x: 1.5mm, y: 2mm),
  table.header(..("Item", "Size", "Length", "Qty", "Notes").map(name => field-name(name))),
)
#v(3mm)
#field-name[Notes]
