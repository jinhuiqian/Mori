package dev.mori

import android.icu.text.BreakIterator
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import java.util.Locale

internal fun fittedFileName(name:String,ends:List<Int>,fits:(String)->Boolean):String{
    val hint=MoriEditor.fileName(name,ends.lastIndex)?:return name
    val stem=ends.lastIndex-hint[0]
    if(stem<=0||name.length-ends[stem]!=hint[0])return name
    val ext=name.substring(ends[stem])
    var tail=ext
    var kept=0
    for(i in 2 until hint.size){
        val n=hint[i]
        if(n<=0||n>=stem)continue
        val attempt=name.substring(ends[stem-n])
        if(fits(name.substring(0,ends[minOf(stem,hint[1])])+"…"+attempt)){
            kept=n
            tail=attempt
            break
        }
    }
    var low=0
    var high=if(hint[1]==0)0 else stem-kept
    while(low<high){
        val mid=(low+high+1)/2
        if(fits(name.substring(0,ends[mid])+"…"+tail))low=mid else high=mid-1
    }
    return when{
        low>0||fits("…"+tail)->name.substring(0,ends[low]).trimEnd()+"…"+tail
        fits(ext)->ext
        else->name
    }
}

@Composable internal fun FileNameText(name:String,fontSize:TextUnit,fontWeight:FontWeight,
    maxLines:Int=1,lineHeight:TextUnit=TextUnit.Unspecified,color:Color=Color.Unspecified,
    minimumWidthPx:Int=0){
    val style=LocalTextStyle.current.merge(TextStyle(fontSize=fontSize,fontWeight=fontWeight,lineHeight=lineHeight))
    val density=LocalDensity.current
    val bound=name.length*with(density){fontSize.toPx()}*1.15f
    if('.' !in name || bound < minimumWidthPx){
        Text(name,style=style,color=color,maxLines=maxLines,overflow=TextOverflow.Ellipsis)
        return
    }
    BoxWithConstraints{
        val width=constraints.maxWidth
        val label=if(!constraints.hasBoundedWidth||width<=0||bound<width)name else{
            val measure=rememberTextMeasurer(cacheSize=1)
            remember(name,width,style,maxLines,measure){
                fun fits(value:String)=!measure.measure(value,style=style,maxLines=maxLines,
                    overflow=TextOverflow.Ellipsis,constraints=Constraints(maxWidth=width)).hasVisualOverflow
                if(fits(name))name else{
                    val chars=BreakIterator.getCharacterInstance(Locale.ROOT)
                    chars.setText(name)
                    val ends=ArrayList<Int>(name.length+1)
                    var i=chars.first()
                    while(i!=BreakIterator.DONE){ends.add(i);i=chars.next()}
                    fittedFileName(name,ends,::fits)
                }
            }
        }
        val semantics=if(label==name)Modifier else Modifier.clearAndSetSemantics{text=AnnotatedString(name)}
        Text(label,semantics,style=style,color=color,maxLines=maxLines,overflow=TextOverflow.Ellipsis)
    }
}
