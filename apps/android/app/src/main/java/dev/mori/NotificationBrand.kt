package dev.mori

import android.content.Context
import android.graphics.BitmapFactory
import android.graphics.drawable.Icon

object NotificationBrand {
 /** Carry the status glyph's pixels instead of a cached resource reference. */
 fun small(c:Context):Icon = Icon.createWithBitmap(BitmapFactory.decodeResource(c.resources,R.drawable.mori_notification_small))
 fun large(c:Context):Icon = Icon.createWithResource(c,R.drawable.mori_app_icon)
}
