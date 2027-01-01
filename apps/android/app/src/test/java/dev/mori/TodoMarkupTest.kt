package dev.mori
import org.junit.Assert.*
import org.junit.Test
class TodoMarkupTest {
 @Test fun utf16StylesRespectHeadingsLinksAndLiteralText(){
    val value=TodoMarkup.render("## **😀标题**\r\n> - _备注_ [打开](https://example.com/资料)")
    assertEquals("😀标题\n• 备注 打开",value.text)
    val heading=value.runs.first()
    assertEquals(4,heading.end)
    assertEquals(TodoMarkup.BOLD or TodoMarkup.HEADING,heading.style)
    val link=value.runs.last()
    assertEquals("打开",value.text.substring(link.start,link.end))
    assertEquals("https://example.com/资料",link.url)
    assertFalse(TodoMarkup.hasLink("[x](https://user@example.com/)","https://user@example.com/"))
    assertEquals("未闭合 **abc",TodoMarkup.plain("未闭合 **abc"))
 }
 @Test fun renderedCopyMatchesDesktop(){assertEquals("标题\n重点 和 补充\n• 官网\na_b_c",TodoMarkup.plain("# 标题\n**重点** 和 _补充_\n- [官网](https://example.com)\n`a_b_c`"))}
 @Test fun literalPathsAndRemoteImagesArePreserved(){val value="my_folder_name ![图](https://example.com/image.png)";assertEquals(value,TodoMarkup.plain(value))}
 @Test fun onlyExistingWebLinksOpen(){assertTrue(TodoMarkup.hasLink("[官网](https://example.com)","https://example.com"));assertFalse(TodoMarkup.hasLink("[执行](file:///secret)","file:///secret"));assertFalse(TodoMarkup.hasLink("[官网](https://example.com)","https://other.example"))}
}
