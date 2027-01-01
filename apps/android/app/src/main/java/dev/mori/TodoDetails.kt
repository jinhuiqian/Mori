package dev.mori

import org.json.JSONArray
import org.json.JSONObject

internal object TodoDetails {
    fun isField(key: String) = key == "labels" || key == "relatedPerson"

    private fun validText(text: String, max: Int) =
        text.length <= max && text == text.trim() && text.none { it.isISOControl() }

    fun validLabel(text: String) = text.isNotEmpty() && validText(text, 24)

    fun labels(row: TodoRow): List<String> =
        (row.details["labels"]?.value as? JSONArray)?.let { values ->
            (0 until values.length()).map { values.getString(it) }
        }.orEmpty()

    fun rememberUsedLabels(state: TodoState) {
        for (row in state.rows) if (!row.deleted) state.labelCatalog.addAll(labels(row))
    }

    fun createLabel(state: TodoState, input: String) {
        val label = input.trim()
        require(validLabel(label)) { "请输入 24 个字符以内的标签名。" }
        require(state.labelCatalog.none { it.equals(label, ignoreCase = true) }) { "已有同名标签" }
        state.labelCatalog.add(label)
    }

    fun deleteLabel(state: TodoState, input: String, actor: Int = 0): Int {
        val label = input.trim()
        require(validLabel(label)) { "标签名称无效。" }
        require(actor in 0..1)
        state.labelCatalog.remove(label)
        var updated = 0
        for (row in state.rows) {
            if (row.deleted) continue
            val prior = labels(row)
            if (label !in prior) continue
            // One clock step per affected row, as in TodoState.patch. Validate
            // the entire snapshot once instead of once per assigned task.
            state.clock = Math.addExact(state.clock, 1L)
            row.details["labels"] = TodoField(state.clock, actor, JSONArray(prior.filterNot { it == label }))
            updated++
        }
        if (updated > 0) state.validate()
        return updated
    }

    fun valid(key: String, value: Any?): Boolean = when (key) {
        "labels" -> value is JSONArray && value.length() <= 6 &&
            (0 until value.length()).map { value.get(it) }.let { labels ->
                labels.distinct().size == labels.size &&
                    labels.all { it is String && validLabel(it) }
            }
        "relatedPerson" -> value is String && validText(value, 80)
        else -> false
    }

    fun read(value: Any?): JSONObject {
        if (value == null || value === JSONObject.NULL) return JSONObject()
        require(value is JSONObject && value.keys().asSequence().all { valid(it, value.get(it)) }) {
            "标签或关联人格式有误。每项最多 6 个标签，标签最多 24 字，姓名最多 80 字。"
        }
        return value
    }

    fun addTo(row: TodoRow, view: JSONObject): JSONObject {
        row.details.forEach { (key, field) -> view.put(key, field.value) }
        return view
    }

    fun matches(row: TodoRow, details: JSONObject) = details.keys().asSequence().all { key ->
        val saved = row.details[key]?.value
        val candidate = details.get(key)
        if (candidate is JSONArray) saved is JSONArray && saved.toString() == candidate.toString()
        else saved == candidate
    }

    fun save(store: TodoStore, args: JSONObject, actor: Int = 0) {
        val id = args.optString("id")
        val details = read(args.opt("details"))
        store.update { state ->
            val row = state.find(id)?.takeIf { it.kind == "item" || it.kind == "routine" }
                ?: error("事项已移除，请刷新列表。")
            if (details.length() != 0) state.patch(id, row.kind, details, actor)
        }
    }
}
