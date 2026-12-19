# Binding Structures

How common hand-binding structures map to Quire settings. The list follows the structure
families in BoekBindBoetiek's binding reference. Quire prints the text block and its marks;
covers, boards, endbands, spine linings, and glue are bench work outside Quire (`DA-09`).

Set the fold and sheet size on the **Impose** ribbon, or in **Page & Paper** with how the pages
fit the sheet and the binding direction. **Signatures** holds the signature presets and sizes, the
page range, blank page placement, and flyleaves, beside the folded gathering and a map of every
signature. **Impose & Sewing Options** contains the printer, sewing marks, and creep.

## Shared settings

| Setting | Values | Use |
|---|---|---|
| Signature presets | Standard (4 sheets), Single Booklet (all sheets, up to 64), Perfect Bound (1 sheet), Custom | How sheets gather into signatures. Enter a sheet count for each signature to set a custom schedule. |
| Sewing station marks | Off, Outside spine, Signature centerfold, All folio folds | Where piercing guides print. Signature centerfold marks the valley you sew from inside. Outside spine marks the spine of each signature's outer sheet, for punching from outside. All folio folds marks every sheet. |
| Stations | 2 to 12 | Sewing positions along each fold, including the two end stations. Each inner station can have one hole or a pair. |
| End station inset | mm | Distance from the head and tail edges to the end stations. |
| Tape width | mm, `0` for single holes | Above `0`, each inner station prints as a pair of holes that straddle a tape or cord. |
| Front flyleaves, Back flyleaves | leaves | Blank leaves inside the first and last signature, for endpapers sewn with the block. |
| Creep | Auto or manual mm | Shifts inner pages toward the spine so a thick signature trims evenly. |

## Proofs and reprints

For a 56-page folio with no flyleaves, enter `4, 3, 3, 4` for four signatures covering
pages 1–16, 17–28, 29–40, and 41–56. To check the fold and page order, download the first
signature from the map in **Signatures**. Print both sides at actual size, nest the sheets, and fold.
**Test Print** makes a separate sample for checking size and alignment.

To replace a spoiled signature, keep the original settings and download that signature
from the map. Changing **Source page range** rebuilds the layout with the current schedule.

## Sewn through the fold

| Structure | Signature preset | Sewing marks | Stations and tape | Notes |
|---|---|---|---|---|
| Pamphlet stitch | Single Booklet | Signature centerfold | 3 or 5, tape `0` | One signature. End stations are plain holes; the thread ties off at the centre. Use Auto creep. |
| Long stitch, buttonhole, link stitch | Standard, or Custom | Signature centerfold | Match the cover slots, tape `0` | Sewn through a slotted or pierced limp cover. End stations take kettle or link stitches. |
| Sewing on tapes or cords | Standard, or Custom | Signature centerfold | Tape width for tapes or cords | Inner stations print as pairs straddling each tape or cord, ready for boards or a cover. |
| Coptic | Standard | Signature centerfold | Even count, often 4 or 6, tape `0` | Exposed spine. Every station chains to the signature before; the first and last signatures chain to the boards. |
| Secret Belgian | Standard | Signature centerfold | Match the cover's spine stations, tape `0` | The cover is woven separately; the text block is a plain multi-signature sew. |
| Concertina with sewn pleats | Standard or smaller | Signature centerfold | 3, tape `0` | Each signature is pamphlet-sewn into one pleat of the concertina. |

## Text block for a covered binding

These share one sewn text block; the covering differs.

| Structure | Signature preset | Sewing marks | Stations and tape | Notes |
|---|---|---|---|---|
| Bound on boards | Standard | Signature centerfold | Tape width for tapes or cords | Boards laced or glued on before covering. |
| Case binding | Standard | Signature centerfold | Tape width for tapes | The case is made apart and cased in. Add flyleaves for endpapers. |
| German (Bradel) | Standard | Signature centerfold | Tape width for tapes or cords | Boards attached to the text block with deep hinge grooves (often covered in three pieces). |
| French | Standard | Signature centerfold | Tape width for cords | Sewn on cords laced into the boards. |
| English | Standard | Signature centerfold | Tape width for tapes or cords | Boards attached to the sewn block before covering. |
| Springback, ledger | Standard or Custom | Signature centerfold | Tape width for tapes | Flat-opening account book. Thicker signatures need more creep. |

## Other structures

| Structure | Settings | Notes |
|---|---|---|
| Perfect binding | Perfect Bound preset, sewing marks Off | Single folded sheets, glued at the spine. Widen the inner margin for the milled or notched spine. |
| Dos-à-dos | Split the book into two books (**Split Books**) and impose each | Two text blocks share the middle board. Each block takes the settings of its own sewing. |
| French doors | Impose the text block as for its sewing | The two-flap cover is bench work. |

## Single-leaf bindings

Stab binding, overcast, Keith Smith single-sheet structures, and screw-post bindings hold loose
leaves through the inner margin, not through a fold. Print the Reading PDF duplex and trim to
the leaf. Widen the **Inner** margin (Typeset) by the depth the holes or posts take, so text
clears them: about 10 to 15 mm for stab holes, 15 to 20 mm for screw posts, a few mm for
overcasting. Quire prints no punching guide for these yet (see [IDEAS.md](IDEAS.md)).
