package dev.thingmaker.remote

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.view.View
import android.widget.RemoteViews
import org.json.JSONObject
import java.text.DateFormat
import java.util.Date

/**
 * The crew on the home screen: a large widget listing the most urgent
 * sessions and a small one with the headline. Both show the digest the
 * computer publishes (`thingmaker://crew`), kept here so they still say
 * something while the computer is away; a tap opens the app on that session.
 * There is nothing to approve: the computer answers permission requests
 * from the project's trust.
 */
object CrewWidgets {
    const val EXTRA_SESSION = "dev.thingmaker.remote.CREW_SESSION"
    /** What the screens read as "open Home" rather than a session. */
    const val HOME = "home"
    private const val PREFS = "crew"
    private const val ROWS = 3

    private val ROW = intArrayOf(R.id.crew_row0, R.id.crew_row1, R.id.crew_row2)
    private val BOT = intArrayOf(R.id.crew_bot0, R.id.crew_bot1, R.id.crew_bot2)
    private val TITLE = intArrayOf(R.id.crew_title0, R.id.crew_title1, R.id.crew_title2)
    private val LINE = intArrayOf(R.id.crew_line0, R.id.crew_line1, R.id.crew_line2)
    private val PROGRESS = intArrayOf(R.id.crew_progress0, R.id.crew_progress1, R.id.crew_progress2)
    private val SMALL_BOT = intArrayOf(R.id.crew_small_bot0, R.id.crew_small_bot1, R.id.crew_small_bot2)

    private const val WARN = 0xFFE6B566.toInt()
    private const val ERROR = 0xFFF08A8A.toInt()
    private const val OK = 0xFF8FD3A1.toInt()
    private const val INFO = 0xFF7FB3FF.toInt()
    private const val TEXT_2 = 0xFFC9C9C9.toInt()
    private const val MUTED = 0xFF8F8F8F.toInt()

    /** A new digest from the computer. */
    fun store(context: Context, digest: JSONObject) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString("digest", digest.toString())
            .putLong("at", System.currentTimeMillis())
            .apply()
        refresh(context)
    }

    /** Whether the line to the computer is up: the widgets say "as of" when it is not. */
    fun online(context: Context, online: Boolean) {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        if (prefs.getBoolean("online", false) == online) return
        prefs.edit().putBoolean("online", online).putLong("at", if (online) System.currentTimeMillis() else prefs.getLong("at", 0)).apply()
        refresh(context)
    }

    fun refresh(context: Context) {
        val manager = AppWidgetManager.getInstance(context) ?: return
        val large = manager.getAppWidgetIds(ComponentName(context, CrewWidgetLarge::class.java))
        val small = manager.getAppWidgetIds(ComponentName(context, CrewWidgetSmall::class.java))
        if (large.isEmpty() && small.isEmpty()) return
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val digest = prefs.getString("digest", null)?.let { runCatching { JSONObject(it) }.getOrNull() }
        val text = AppSettings.localized(context)
        val stamp = when {
            digest == null -> ""
            prefs.getBoolean("online", false) -> text.getString(R.string.crew_now)
            else -> text.getString(R.string.crew_as_of, DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(prefs.getLong("at", 0))))
        }
        if (large.isNotEmpty()) manager.updateAppWidget(large, largeViews(context, text, digest, stamp))
        if (small.isNotEmpty()) manager.updateAppWidget(small, smallViews(context, text, digest))
    }

    private fun open(context: Context, session: String): PendingIntent {
        val intent = Intent(context, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .putExtra(EXTRA_SESSION, session)
        // One request code per session, or every row would open the last one set.
        return PendingIntent.getActivity(context, 0x5EED + session.hashCode(), intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    private fun total(digest: JSONObject?): Int {
        val counts = digest?.optJSONObject("counts") ?: return 0
        return listOf("needs", "failed", "working", "turn", "idle").sumOf { counts.optInt(it) }
    }

    /** The headline and its colour, most urgent first. */
    private fun headline(text: Context, digest: JSONObject?): Pair<String, Int> {
        val counts = digest?.optJSONObject("counts") ?: return text.getString(R.string.crew_none) to MUTED
        val needs = counts.optInt("needs") + counts.optInt("failed")
        val turn = counts.optInt("turn")
        val working = counts.optInt("working")
        return when {
            needs == 1 -> text.getString(R.string.crew_needs_one) to (if (counts.optInt("needs") > 0) WARN else ERROR)
            needs > 1 -> text.getString(R.string.crew_needs_many, needs) to (if (counts.optInt("needs") > 0) WARN else ERROR)
            turn == 1 -> text.getString(R.string.crew_turn_one) to OK
            turn > 1 -> text.getString(R.string.crew_turn_many, turn) to OK
            working > 0 -> text.getString(R.string.crew_working, working) to INFO
            total(digest) > 0 -> text.getString(R.string.crew_idle, counts.optInt("idle")) to MUTED
            else -> text.getString(R.string.crew_none) to MUTED
        }
    }

    private fun lineColour(state: String) = when (state) {
        "needs" -> WARN
        "failed" -> ERROR
        "turn" -> OK
        "idle" -> MUTED
        else -> TEXT_2
    }

    private fun largeViews(context: Context, text: Context, digest: JSONObject?, stamp: String): RemoteViews {
        val views = RemoteViews(context.packageName, R.layout.crew_widget_large)
        views.setTextViewText(R.id.crew_heading, text.getString(R.string.crew_title))
        val count = total(digest)
        views.setTextViewText(R.id.crew_count, if (count > 0) count.toString() else "")
        views.setTextViewText(R.id.crew_stamp, stamp)
        views.setOnClickPendingIntent(R.id.crew_header, open(context, HOME))
        val sessions = digest?.optJSONArray("sessions")
        val shown = minOf(ROWS, sessions?.length() ?: 0)
        views.setViewVisibility(R.id.crew_empty, if (shown == 0) View.VISIBLE else View.GONE)
        views.setTextViewText(R.id.crew_empty, text.getString(R.string.crew_none))
        for (i in 0 until ROWS) {
            val session = if (i < shown) sessions?.optJSONObject(i) else null
            if (session == null) {
                views.setViewVisibility(ROW[i], View.GONE)
                continue
            }
            val state = session.optString("state")
            views.setViewVisibility(ROW[i], View.VISIBLE)
            views.setImageViewBitmap(BOT[i], BotBitmap.draw(session.optString("provider"), state == "failed", 2))
            views.setTextViewText(TITLE[i], session.optString("title"))
            views.setTextViewText(LINE[i], session.optString("line"))
            views.setTextColor(LINE[i], lineColour(state))
            val totalSteps = session.optInt("total")
            views.setViewVisibility(PROGRESS[i], if (totalSteps > 0) View.VISIBLE else View.GONE)
            if (totalSteps > 0) views.setProgressBar(PROGRESS[i], totalSteps, session.optInt("done"), false)
            views.setInt(ROW[i], "setBackgroundResource", if (state == "needs") R.drawable.crew_row_needs else 0)
            views.setOnClickPendingIntent(ROW[i], open(context, session.optString("id")))
        }
        val more = count - shown
        views.setViewVisibility(R.id.crew_more, if (shown > 0 && more > 0) View.VISIBLE else View.GONE)
        views.setTextViewText(R.id.crew_more, text.getString(R.string.crew_more, more))
        return views
    }

    private fun smallViews(context: Context, text: Context, digest: JSONObject?): RemoteViews {
        val views = RemoteViews(context.packageName, R.layout.crew_widget_small)
        val (headline, colour) = headline(text, digest)
        views.setTextViewText(R.id.crew_small_text, headline)
        views.setTextColor(R.id.crew_small_text, colour)
        val sessions = digest?.optJSONArray("sessions")
        for (i in SMALL_BOT.indices) {
            val session = sessions?.optJSONObject(i)
            if (session == null) {
                views.setViewVisibility(SMALL_BOT[i], View.GONE)
                continue
            }
            views.setViewVisibility(SMALL_BOT[i], View.VISIBLE)
            views.setImageViewBitmap(SMALL_BOT[i], BotBitmap.draw(session.optString("provider"), session.optString("state") == "failed", 1))
        }
        val first = sessions?.optJSONObject(0)?.optString("id")
        views.setOnClickPendingIntent(R.id.crew_small, open(context, if (first != null && (digest?.optJSONObject("counts")?.let { it.optInt("needs") + it.optInt("failed") } ?: 0) > 0) first else HOME))
        return views
    }
}

/** The large crew widget: the most urgent sessions, each opening the app on it. */
class CrewWidgetLarge : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) = CrewWidgets.refresh(context)
}

/** The small crew widget: the headline and a few robots. */
class CrewWidgetSmall : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) = CrewWidgets.refresh(context)
}
