# Annotate a capture

The annotation editor draws arrows, shapes, text and numbers on a screenshot, hides private parts, crops it and puts a background around it. It always saves a new copy, so your original stays as it was.

## Open the editor

Click **Annotate** in the panel that appears after a capture. For the newest screenshot you can also choose **Annotate Latest** from the Bugle menu. For recordings, use the [video editor](video-editor.md).

The tools are in a row at the top. Rest the pointer on a button to see its name and key. You can have several editors open at once.

![The editor with an arrow, a label, a frame, two numbered steps and a blacked-out address on a screenshot with a peach background](../../site/img/editor.png)

## The tools

Click a tool, then drag on the picture. You can also press its key.

| Tool | Key | What it does |
|---|---|---|
| **Select and move** | V | Picks something you drew, to move, resize or delete it |
| **Arrow** | A | Drag from the tail to the tip |
| **Rectangle** | R | Draws a frame |
| **Ellipse** | O | Draws an oval |
| **Line** | L | Draws a straight line |
| **Pen** | P | Draws freehand |
| **Text** | T | Click where the label should go, then type |
| **Highlight** | H | Colors an area like a marker pen |
| **Numbered step** | N | Places 1, 2, 3 and so on with each click |
| **Redact** | B | Hides what is under it. See [Hide private information](#hide-private-information) |
| **Spotlight** | S | Darkens everything outside the area you drag |
| **Crop** | C | Keeps only the area you drag |

Hold Shift while you drag to keep lines and arrows at steps of 45 degrees, and to get a square or a circle.

Use one spotlight per picture. A second one also darkens the first.

## Write text

1. Press T and click on the picture.
2. Type. Press Shift-Return for a new line.
3. Press Return to finish, or Esc to throw the label away.

A click elsewhere also finishes the label and starts a new one there. To change a label later, press V and double-click it. Esc then keeps the old text. Labels can use most languages, but not emoji.

## Colors, sizes and styles

The toolbar has eight colors and three sizes, **S**, **M** and **L**. The size sets the thickness of lines and the size of text. A choice applies to what you draw next. If something is selected, it changes that too.

The **Style** menu works when the arrow or redact tool is active, or when you have selected an arrow or a redaction:

- Arrows can be **Standard**, **Double-headed**, **Slim** or **Tapered**.
- Redactions can be **Pixelate**, **Blur**, **Black out** or **Secure blur**.

The menu shows the name of the current style. For redactions it also warns that **Pixelate** and **Blur** are not safe for secrets.

## Move, change and delete

Press V, then click a shape. Drag it to move it. Drag one of the round handles to resize it. Pen strokes, text and numbers have no handles, but you can move them. Press Delete to remove the shape.

Press ⌘Z to undo and ⇧⌘Z to redo. This also works for the crop and the background. Bugle remembers the last 200 steps until you close the window.

Esc goes back one step at a time. It cancels a drag, then drops the selection, then returns to the select tool. It never closes the window.

## Hide private information

Press B, choose a style in the menu, and drag over the part you want to hide.

| Style | Safe for passwords and keys? | What it does |
|---|---|---|
| **Black out** | Yes | Replaces the area with solid black. Nothing of it is left |
| **Secure blur** | Better than the two below, but use black for real secrets | Pixelates, blurs and pixelates again |
| **Pixelate** | No | Makes large blocks. This is the style you start with |
| **Blur** | No | Makes the area soft |

Blurred or pixelated text can sometimes be worked out again, above all short text in a known font such as a card number. Use those styles for faces or for things that only distract.

> For passwords, keys, addresses and numbers, choose **Black out** and cover the whole text with a little room around it.

Also remember the original. The saved copy has the area removed for good, and nobody can take the redaction off. But the first screenshot still shows everything:

- It is still in your save folder. Delete it in Finder if you do not need it.
- If [sync](sync.md) runs after every capture, the original has already been sent. Delete it there too.
- If Bugle copies every capture to the clipboard, the original may still be there. Copy something else.

## Crop

1. Press C and drag over the part you want to keep.
2. Drag inside the frame to move it, or a corner to resize it.
3. Choose another tool or press Esc. The editor now shows only that part.

Press C again to see the whole picture and change the crop. Press Delete while the crop tool is active to remove it. What you drew stays in its place.

## Add a background

The **Canvas** menu puts space around the picture. Choose a **Padding** of **Small**, **Medium** or **Large**, and a **Background**: **Transparent**, **White**, **Sunset**, **Ocean**, **Forest**, **Candy**, **Peach**, **Mint**, **Midnight** or **Graphite**. The picture also gets round corners and a shadow. If you choose only a background, Bugle adds **Medium** padding. The menu then shows the name of the background instead of **Canvas**.

To remove it all, open the same menu and choose **None** under **Padding**. If you save as JPEG, a transparent background becomes white, because JPEG cannot store transparency. Use PNG to keep it.

## Zoom

The menu at the bottom right shows the zoom. It changes only your view, not the saved picture.

| To do this | Press |
|---|---|
| Zoom in or out | ⌘+ or ⌘−, or pinch on the trackpad |
| Show the picture at actual size | ⌘1 |
| Fit the picture in the window | ⌘0 |

## Save or copy

Click **Save** or press ⌘S. Bugle writes a new file to your save folder, in the format from your settings, and closes the window. The panel in the corner then shows the annotated copy. The original file does not change. If you drew nothing, **Save** closes the window and writes no file.

Press ⌘C or click the copy button to put the annotated picture on the clipboard. The window stays open and no file is written.

> A saved copy is a normal picture. You can open it again and add more, but you can no longer move or delete what you drew before.

## Close without saving

If you close the window with ⌘W and have not saved, Bugle asks **Save your annotations?** Choose **Save**, **Cancel** to go on, or **Discard** to lose them. Copying does not count as saving, so Bugle asks then too.

**Quit Bugle** does not work while an editor has unsaved changes. Bugle tells you to save or close it first. Logging out or restarting the Mac does not wait for you, and unsaved annotations are lost. Bugle keeps no draft.

## Use another app

If you prefer another app for drawing, the **Annotate** button in the panel can open that one. Set `annotate_app` in the [config file](config.md). That app then changes the screenshot itself, not a copy. The command line can also annotate pictures. See [Command line](cli.md).
