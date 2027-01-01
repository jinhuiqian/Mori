package dev.mori

import android.content.Intent
import android.graphics.Paint
import android.view.View
import android.widget.FrameLayout
import android.widget.TextView
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

/** Inflate the actual widget resources without binding a launcher or reading the store. */
@RunWith(AndroidJUnit4::class)
class TodoWidgetCollectionTest {
    @Test fun rendersOnlyRequestedRowsWithStableIdsAndAccessibleActions() {
        val env = InstrumentationRegistry.getInstrumentation()
        val c = env.targetContext
        val day = "2026-10-26"
        val rows = listOf(
            TodayTodo.Entry("routine:r", "routine", "r", "出门检查", false, false, checksTotal = 2, checksDone = 1),
            TodayTodo.Entry("check:r:c", "check", "r", "钥匙", true, true, depth = 1),
            TodayTodo.Entry("item:n", "item", "n", "备忘", false, false),
        )
        val projection = TodayTodo.Projection(day, 4L, rows)
        val token = Intent().putExtra("widgetNonce", "synthetic")
        env.runOnMainSync {
            for (dark in listOf(false, true)) {
                val (_, items, ids) = TodoWidget.collection(c, token, projection, dark)
                assertEquals(3, items.size)
                assertNotSame(items[1], items[1])
                assertEquals(rows.map { TodayTodo.stableId(day, it.key) }, ids)
                val parent = FrameLayout(c)
                val check = items[1].apply(c, parent)
                val label = check.findViewById<TextView>(R.id.todo_widget_text)
                assertEquals("钥匙", label.text.toString())
                assertTrue(label.paintFlags and Paint.STRIKE_THRU_TEXT_FLAG != 0)
                assertEquals("取消完成：钥匙", check.findViewById<View>(R.id.todo_widget_check).contentDescription)
                assertEquals((24*c.resources.displayMetrics.density).toInt(), check.findViewById<View>(R.id.todo_widget_row).paddingLeft)
                val routine = items[0].apply(c, parent)
                assertEquals("固定待办 · 1/2", routine.findViewById<TextView>(R.id.todo_widget_detail).text.toString())
                assertEquals(View.INVISIBLE, routine.findViewById<View>(R.id.todo_widget_check).visibility)
                val note = items[2].apply(c, parent)
                assertEquals("笔记", note.findViewById<TextView>(R.id.todo_widget_detail).text.toString())
                assertEquals("编辑：备忘", note.findViewById<View>(R.id.todo_widget_body).contentDescription)
                assertFalse(token.hasExtra("widgetKey"))
            }
        }
    }
}
