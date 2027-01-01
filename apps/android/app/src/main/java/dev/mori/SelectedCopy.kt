package dev.mori

internal fun selectedCopyText(original:String,selected:Any?,hasSelection:Boolean):String {
 if(!hasSelection)return original
 if(selected !is String||selected.isEmpty()||!original.contains(selected))throw BridgeFailure("selection_changed","选中的文字已变化，请重新选择。")
 return selected
}

internal fun mergedHistoryText(rows:List<ClipboardHistoryRow>,ids:Any?,separator:Any?):String {
 if(ids !is List<*> || ids.size !in 1..1000 || separator !is String ||
    (separator!=" " && separator!="\n") || ids.toSet().size!=ids.size)
  throw BridgeFailure("history_invalid","请选择要合并的记录。")
 val indexed=rows.associateBy{it.id}
 return buildString {
  for(id in ids){
   val row=indexed[id as? String]?:throw BridgeFailure("history_missing","部分记录已移除，请重新选择。")
   if(row.secret)throw BridgeFailure("history_private","敏感记录只能单独复制。")
   if(isNotEmpty())append(separator)
   if(length+row.text.length>128*1024)throw BridgeFailure("history_size","合并内容过长，请分批复制。")
   append(row.text)
  }
 }
}
