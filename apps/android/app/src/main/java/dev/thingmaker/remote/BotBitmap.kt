package dev.thingmaker.remote

import android.graphics.Bitmap

/**
 * The desktop's tiny pixel robots (TinyBot.tsx), drawn as bitmaps for the
 * home-screen widgets: the same heads, faces and provider colours, so a
 * session looks the same on the phone as in the Office.
 */
object BotBitmap {
    private class Palette(val ball: Int, val ear: Int, val shell: Int, val shade: Int, val visor: Int, val eye: Int, val chassis: Int, val stick: Int)

    private fun c(hex: String) = (0xFF shl 24) or hex.removePrefix("#").toInt(16)

    private val BRIGHT = mapOf(
        "claude" to Palette(c("#ef8a5b"), c("#e0784b"), c("#f6dccb"), c("#d4a88d"), c("#2b1e1a"), c("#ffe9dc"), c("#efcdb8"), c("#8a6a5c")),
        "codex" to Palette(c("#7b98ff"), c("#5a7cf2"), c("#e1e8ff"), c("#a3b4ee"), c("#151a33"), c("#d6e2ff"), c("#c7d3fb"), c("#5d6aa6")),
        "gemini" to Palette(c("#4285f4"), c("#4285f4"), c("#f7f8fc"), c("#cfd5e2"), c("#1a1c24"), c("#8ab4f8"), c("#e6e9f1"), c("#9aa0b0")),
        "local" to Palette(c("#5fbf7a"), c("#3f9d5c"), c("#d9f2e1"), c("#9cc9aa"), c("#13241a"), c("#c9f7d8"), c("#bfe3cb"), c("#4f7a5e")),
    )

    private val DIM = mapOf(
        "claude" to Palette(c("#6b5249"), c("#5e463d"), c("#7a6a63"), c("#5e504a"), c("#2a2321"), c("#9a8a83"), c("#6b5d57"), c("#4f423d")),
        "codex" to Palette(c("#4b5478"), c("#424a6b"), c("#656b80"), c("#4f5468"), c("#1e2030"), c("#858ba3"), c("#5a6075"), c("#40455a")),
        "gemini" to Palette(c("#55585f"), c("#55585f"), c("#7c7f87"), c("#5f626a"), c("#23252b"), c("#8f93a0"), c("#6c6f77"), c("#44474e")),
        "local" to Palette(c("#4b5f51"), c("#43554a"), c("#6b7a70"), c("#526157"), c("#1d241f"), c("#87978c"), c("#5f6c63"), c("#414c45")),
    )

    private val HEADS = mapOf(
        "claude" to listOf("......AAA......", "......AAA......", ".......S.......", "...HHHHHHHHH...", "..HHHHHHHHHHH..", ".EHHVVVVVVVHHE.", ".EHVVVVVVVVVHE.", ".EHVVVVVVVVVHE.", ".EHVVVVVVVVVHE.", ".EHVVVVVVVVVHE.", "..HHVVVVVVVHH..", "..DHHHHHHHHHD..", "...DDDDDDDDD..."),
        "codex" to listOf("......AAA......", "......AAA......", "....HH.S.HH....", "...HHHHHHHHH...", "..HHHHHHHHHHH..", ".EHHVVVVVVVHHE.", ".EHVVVVVVVVVHE.", ".EHVVVVVVVVVHE.", ".EHVVVVVVVVVHE.", ".EHVVVVVVVVVHE.", "..HHVVVVVVVHH..", "..DHHHHHHHHHD..", "...DDDDDDDDD..."),
        "gemini" to listOf("......AAA......", "......AAA......", ".......S.......", ".....HHHHH.....", "...HHHHHHHHH...", "..HHVVVVVVVHH..", ".EHVVVVVVVVVHE.", "EEHVVVVVVVVVHEE", ".EHVVVVVVVVVHE.", "..HVVVVVVVVVH..", "..HHVVVVVVVHH..", "...DHHHHHHHD...", "....DDDDDDD...."),
        "local" to listOf("......AAA......", "......AAA......", ".......S.......", "..HHHHHHHHHHH..", ".EHHHHHHHHHHHE.", "..HVVVVVVVVVH..", ".EHVVVVVVVVVHE.", "..HVVVVVVVVVH..", ".EHVVVVVVVVVHE.", "..HVVVVVVVVVH..", ".EHHHHHHHHHHHE.", "..DHHHHHHHHHD..", "...DDDDDDDDD..."),
    )
    private val BODY = listOf(".....BBBBB.....", "....BBBBBBB....", "....BB...BB....")

    private val FACES = mapOf(
        "claude" to listOf(5 to 7, 5 to 8, 9 to 7, 9 to 8),
        "codex" to listOf(4 to 6, 5 to 7, 4 to 8, 8 to 8, 9 to 8, 10 to 8),
        "gemini" to listOf(5 to 6, 4 to 7, 5 to 7, 6 to 7, 5 to 8, 9 to 6, 8 to 7, 9 to 7, 10 to 7, 9 to 8),
        "local" to listOf(5 to 6, 9 to 6, 6 to 8, 7 to 8, 8 to 8),
    )
    private val SHUT = listOf(4 to 8, 5 to 8, 9 to 8, 10 to 8)
    private val GEMINI_EARS = listOf("#ea4335", "#ea4335", "#f27b2b", "#9b6fe8", "#fbbc04", "#4285f4", "#a5c83c", "#4285f4", "#34a853", "#34a853").map(::c)
    private val SPARK_EYES = listOf("#ea4335", "#fbbc04", "#ffffff", "#4285f4", "#34a853").map(::c)

    private val cache = HashMap<String, Bitmap>()

    /** A robot `scale` pixels per dot; `done` dims it and shuts its eyes, as for a stopped session. */
    fun draw(provider: String, done: Boolean, scale: Int): Bitmap = cache.getOrPut("$provider:$done:$scale") {
        val kind = if (HEADS.containsKey(provider)) provider else "claude"
        val palette = (if (done) DIM else BRIGHT).getValue(kind)
        val dots = Bitmap.createBitmap(15, 16, Bitmap.Config.ARGB_8888)
        var ear = 0
        HEADS.getValue(kind).forEachIndexed { y, row ->
            row.forEachIndexed { x, letter ->
                val colour = when (letter) {
                    'A' -> palette.ball
                    'S' -> palette.stick
                    'H' -> palette.shell
                    'D' -> palette.shade
                    'V' -> palette.visor
                    'E' -> if (kind == "gemini" && !done) GEMINI_EARS[ear++ % GEMINI_EARS.size] else palette.ear
                    else -> null
                }
                if (colour != null) dots.setPixel(x, y, colour)
            }
        }
        BODY.forEachIndexed { i, row -> row.forEachIndexed { x, letter -> if (letter == 'B') dots.setPixel(x, 13 + i, palette.chassis) } }
        val face = if (done) SHUT else FACES.getValue(kind)
        face.forEachIndexed { i, (x, y) -> dots.setPixel(x, y, if (kind == "gemini" && !done) SPARK_EYES[i % SPARK_EYES.size] else palette.eye) }
        Bitmap.createScaledBitmap(dots, 15 * scale, 16 * scale, false)
    }
}
