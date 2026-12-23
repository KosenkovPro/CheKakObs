[CmdletBinding()]
param([string]$Executable='target/release/CheKakObs.exe',[switch]$NewTab,[switch]$Light,[switch]$PinLinks,[switch]$Properties,[switch]$EditProperty,[switch]$LongProperties,[switch]$SplitTab,[switch]$OrderTab,[switch]$StackTab,[switch]$PopoutTab,[switch]$StandaloneTab,[switch]$CreateInWindow,[switch]$DragBetweenWindows,[switch]$DropBeforeNote,[switch]$BlankPanes,[switch]$Down,[switch]$DropIntoGroup,[switch]$FileTabs,[switch]$StackDrag,[switch]$FileGroups,[switch]$TwoFiles,[switch]$OnlyFiles,[switch]$FileWindow,[switch]$ReturnFile,[switch]$SharedFile,[switch]$FourGroups,[switch]$ResizeGroups,[switch]$GridDrag,[switch]$GridReader,[switch]$GridStart,[switch]$GridHeader,[switch]$GridMedia)
if($GridMedia){
    if($GridStart){throw 'Запустите GridMedia отдельно от GridStart'}
    $GridDrag=$true
}
if($GridHeader){
    if($GridReader -or $GridStart){throw 'Запустите GridHeader отдельно от GridReader и GridStart'}
    $GridDrag=$true
}
if($GridReader -and $GridStart){throw 'Запустите GridReader отдельно от GridStart'}
if($GridReader -or $GridStart){$GridDrag=$true}
if($GridDrag){if($ResizeGroups){throw 'Запустите GridDrag отдельно от ResizeGroups'};$FourGroups=$true}
if($ResizeGroups){$FourGroups=$true}
if($FourGroups){$SharedFile=$true}
if($SharedFile){
    if($FileWindow -or $ReturnFile -or $FileGroups -or $TwoFiles -or $OnlyFiles -or $StackDrag -or $StackTab){throw 'Запустите SharedFile отдельно'}
    $FileTabs=$true
}
if($ReturnFile){$FileWindow=$true}
if($FileWindow){$FileTabs=$true;if($OnlyFiles -or $TwoFiles -or $FileGroups -or $StackDrag -or $StackTab){throw 'Запустите FileWindow отдельно'}}
if($OnlyFiles){$TwoFiles=$true}
if($TwoFiles){$FileGroups=$true}
if($FileGroups){$FileTabs=$true;if($StackTab -or $StackDrag){throw 'Запустите FileGroups отдельно от StackTab и StackDrag'}}
if($StackDrag){$FileTabs=$true;$StackTab=$true}
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms
if(!('WorkspaceCapture' -as [type])){
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class WorkspaceCapture {
 delegate bool Callback(IntPtr h,IntPtr context);
 [DllImport("user32.dll")] static extern bool EnumWindows(Callback callback,IntPtr context);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint id);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h,System.Text.StringBuilder text,int max);
 public static IntPtr Find(uint pid,string title){
     IntPtr result=IntPtr.Zero;
     EnumWindows((h,ctx)=>{
         uint id;
         GetWindowThreadProcessId(h,out id);
         if(id!=pid)return true;
         var text=new System.Text.StringBuilder(256);
         GetWindowText(h,text,256);
         if(text.ToString()!=title)return true;
         result=h;
         return false;
     },IntPtr.Zero);
     return result;
 }
 [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left,Top,Right,Bottom; }
 [StructLayout(LayoutKind.Sequential)] public struct Point { public int X,Y; }
 [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h,ref Point p);
 [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Point p);
 [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h,out Rect r);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out Rect r);
 [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x,int y,int w,int height,uint flags);
 [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h,int x,int y,int w,int height,bool repaint);
 [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h,uint msg,IntPtr wp,IntPtr lp);
 [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h,IntPtr dc,uint flags);
}
"@
}
$second=[Windows.Forms.Screen]::AllScreens | Where-Object {!$_.Primary} | Select-Object -First 1
if(!$second){throw 'Нужен второй монитор'}
$area=$second.WorkingArea
$dir=Join-Path $PSScriptRoot ('../target/checks/workspace-'+[guid]::NewGuid().ToString('N'))
$vault=Join-Path $dir 'Экспедиция'
New-Item -ItemType Directory -Path $vault | Out-Null
$dir=(Resolve-Path $dir).Path
$vault=(Resolve-Path $vault).Path
Write-Host $dir
if($Down -and !$SharedFile){$BlankPanes=$true}
if($FileTabs){
    Set-Content -NoNewline -LiteralPath (Join-Path $vault 'Атлас.md') -Value "# Атлас`n`nМаршрут экспедиции и список наблюдений.`n`n- [[Доска.canvas]]`n- [[Реестр.base]]" -Encoding utf8NoBOM
    $board=if($TwoFiles -or $FileWindow -or $SharedFile){
        '{"nodes":[{"id":"a","type":"text","text":"Северная станция","x":0,"y":0,"width":220,"height":90,"color":"5"},{"id":"b","type":"text","text":"Журнал наблюдений","x":0,"y":180,"width":220,"height":90,"color":"4"}],"edges":[{"id":"route","fromNode":"a","fromSide":"bottom","toNode":"b","toSide":"top"}]}'
    }else{'{"nodes":[],"edges":[]}'}
    if($GridMedia){
        Set-Content -LiteralPath (Join-Path $vault 'Атлас.md') -Encoding utf8NoBOM -Value @('# Атлас','![[Схема.svg]]','![[Этап]]')
        Set-Content -LiteralPath (Join-Path $vault 'Этап.md') -Encoding utf8NoBOM -Value '- [ ] Сверить координаты станции'
        Set-Content -LiteralPath (Join-Path $vault 'Схема.svg') -Encoding utf8NoBOM -Value '<svg xmlns="http://www.w3.org/2000/svg" width="236" height="54"><rect width="236" height="54" rx="8" fill="#263954"/><path d="M17 37L78 15L151 37L218 16" stroke="#88e3cd" stroke-width="3" fill="none"/><g fill="#f3c677"><circle cx="17" cy="37" r="5"/><circle cx="78" cy="15" r="5"/><circle cx="151" cy="37" r="5"/><circle cx="218" cy="16" r="5"/></g></svg>'
        Set-Content -LiteralPath (Join-Path $vault 'Рельеф.svg') -Encoding utf8NoBOM -Value '<svg xmlns="http://www.w3.org/2000/svg" width="220" height="90"><rect width="220" height="90" fill="#274561"/><circle cx="174" cy="25" r="14" fill="#ffd391"/><path d="M0 75L59 18L106 64L137 35L220 85V90H0Z" fill="#719bbb"/><path d="M0 85L37 54L92 78L141 55L220 81V90H0Z" fill="#366973"/></svg>'
        $board=$board.Replace('"type":"text","text":"Северная станция"','"type":"file","file":"Рельеф.svg"')
    }
    Set-Content -LiteralPath (Join-Path $vault 'Доска.canvas') -Value $board -Encoding utf8NoBOM
    Set-Content -NoNewline -LiteralPath (Join-Path $vault 'Реестр.base') -Value "views:`n  - type: table`n    name: Наблюдения" -Encoding utf8NoBOM
}elseif(!$BlankPanes){
$extraFields = if ($LongProperties) { (1..38 | ForEach-Object { "поле$_"+": значение $_"+[char]10 }) -join '' } else { '' }
$atlas = @"
---
tags: [полевые, север]
date: 2026-09-11
${extraFields}---
# Атлас

Утром сверили маршрут с [[Карты/Северный берег|картой берега]] и сделали первые снимки.

## Полевые заметки

- [x] Сверить координаты
- [ ] Подготовить [[Отчёт]] к пятнице

> [!note] Наблюдение
> На западной стороне острова ветер тише.

## Маршрут

Сначала идём вдоль **старой тропы**, затем поворачиваем к маяку.
"@
Set-Content -LiteralPath (Join-Path $vault 'Атлас.md') -Encoding utf8NoBOM -NoNewline -Value ($atlas.ReplaceLineEndings("`n"))
foreach($name in 'Дневник/11 сентября','Дневник/12 сентября','Карты/Северный берег','Карты/Тропа к маяку','Материалы/Список оборудования для полевых исследований','Отчёт','Расписание'){
    $path=Join-Path $vault "$name.md"
    [IO.Directory]::CreateDirectory((Split-Path $path))|Out-Null
    Set-Content -LiteralPath $path -Value '[[Атлас]]'
}
}
function Get-WorkspaceHashes([string]$SkipPath='') {
    (Get-ChildItem -LiteralPath $vault -Recurse -File -Force|Where-Object FullName -ne $SkipPath|Sort-Object FullName|ForEach-Object {$_.FullName+(Get-FileHash -LiteralPath $_.FullName).Hash}) -join '|'
}
$before=Get-WorkspaceHashes
$exe=(Resolve-Path -LiteralPath $Executable).Path
$profilePath=Join-Path $dir 'profile'
New-Item -ItemType Directory -Path $profilePath | Out-Null
if($Light){
    # Vault::appearance_dir uses BLAKE3 of the UTF-8 bytes of "desktop".
    $appearance=Join-Path $profilePath 'CheKakObs/appearance/16fa89839d3c0bdf84b19d4c1d2c9a5c8f87b76729286f10899c7e212d75c4be'
    New-Item -ItemType Directory -Path $appearance | Out-Null
    Set-Content -LiteralPath (Join-Path $appearance 'settings.json') -Encoding utf8NoBOM -Value '{"light":true}'
}
if($CreateInWindow){$StandaloneTab=$true}
if($DropBeforeNote){$DragBetweenWindows=$true}
if($DragBetweenWindows -and $StandaloneTab){throw 'Запустите DragBetweenWindows отдельно'}
if($StandaloneTab -or $DragBetweenWindows){$PopoutTab=$true}
function Move-WorkspaceTab {
    if($ReturnFile){$w=1024+($w-$width)}
    $sourceTitle=if($ReturnFile){'Доска.canvas — CheKakObs'}elseif($DropIntoGroup){'Отчёт.md — CheKakObs'}else{'Новая вкладка — CheKakObs'}
    $finalTitle=if($DropIntoGroup -or $ReturnFile){'CheKakObs'}else{'Новая вкладка — CheKakObs'}
    $from=[WorkspaceCapture]::Find($process.Id,$sourceTitle)
    $to=if($DropIntoGroup -or $ReturnFile){$main}else{[WorkspaceCapture]::Find($process.Id,'Атлас.md — CheKakObs')}
    if(!$from -or !$to -or $from -eq $to -or $area.Width -lt 1440 -or $area.Height -lt 620){throw 'Нужны два окна и рабочая область 1440 × 620'}
    foreach($child in $from,$to){
        if([Windows.Forms.Screen]::FromHandle($child).DeviceName -ne $second.DeviceName -or [WorkspaceCapture]::GetDpiForWindow($child) -ne 96){throw 'Нужен второй монитор при 96 DPI'}
        if($child -eq $main){
            $z=if($ReturnFile){[IntPtr](-1)}else{[IntPtr]::Zero}
            if(![WorkspaceCapture]::SetWindowPos($child,$z,($area.Right-$w-10),($area.Top+($area.Height-$height)/2),$w,$height,0)){throw 'Ошибка размещения главного окна'}
            continue
        }
        $left=if($child -eq $from){$area.Left+10}else{$area.Right-710}
        if(![WorkspaceCapture]::MoveWindow($child,$left,($area.Top+10),700,600,$true)){throw 'Ошибка размещения'}
    }
    Start-Sleep -Milliseconds 900
    if($ReturnFile){
        $shot=[Drawing.Bitmap]::new(1024,120)
        $g=[Drawing.Graphics]::FromImage($shot)
        $dc=$g.GetHdc()
        try {
            if(![WorkspaceCapture]::PrintWindow($to,$dc,3)){throw 'Ошибка снимка'}
        } finally {$g.ReleaseHdc($dc);$g.Dispose()}
        try {$shot.Save((Join-Path $dir "target.png"),[Drawing.Imaging.ImageFormat]::Png)} finally {$shot.Dispose()}
    }
    $origin=New-Object 'WorkspaceCapture+Point'
    $point=New-Object 'WorkspaceCapture+Point'
    $point.X=if($ReturnFile){395}elseif($DropIntoGroup){556}elseif($DropBeforeNote){14}else{350}
    $point.Y=if($DropIntoGroup -or $ReturnFile){20}elseif($DropBeforeNote){25}else{300}
    if(![WorkspaceCapture]::ClientToScreen($from,[ref]$origin) -or ![WorkspaceCapture]::ClientToScreen($to,[ref]$point) -or [WorkspaceCapture]::WindowFromPoint($point) -ne $to){throw "Окно назначения перекрыто, точка $($point.X) $($point.Y), цель $to, найдено $([WorkspaceCapture]::WindowFromPoint($point)), источник $from, размер $w $height"}
    $x=$point.X-$origin.X
    $y=$point.Y-$origin.Y
    foreach($event in @(@(0x200,0,45,24),@(0x201,1,45,24),@(0x200,1,66,24),@(0x200,1,$x,$y),@(0x202,0,$x,$y))){
        $message,$buttons,$dx,$dy=$event
        $pos=[IntPtr](($dy -shl 16) -bor ($dx -band 65535))
        if($process.HasExited -or [WorkspaceCapture]::Find($process.Id,$sourceTitle) -ne $from -or ![WorkspaceCapture]::PostMessageW($from,$message,[IntPtr]$buttons,$pos)){throw 'Не удалось перенести вкладку'}
        Start-Sleep -Milliseconds 100
    }
    for($i=0;$i -lt 25 -and [WorkspaceCapture]::IsWindow($from);$i++){Start-Sleep -Milliseconds 100}
    if([WorkspaceCapture]::IsWindow($from) -or [WorkspaceCapture]::Find($process.Id,$finalTitle) -ne $to){throw 'Перенос между окнами не завершился'}
}
$expectedNote=if($CreateInWindow){'Без названия.md'}else{'Дневник/11 сентября.md'}
function Move-WorkspaceHeader([int]$startX,[int]$endX,[int]$y,[int]$endY=$y){
    foreach($event in @(@(0x200,0,$startX,$y),@(0x201,1,$startX,$y),@(0x200,1,($startX-15),$y),@(0x200,1,$endX,$endY),@(0x202,0,$endX,$endY))){
        if($process.HasExited -or [WorkspaceCapture]::Find($process.Id,'CheKakObs') -ne $h -or [Windows.Forms.Screen]::FromHandle($h).DeviceName -ne $second.DeviceName){throw 'Окно теста изменилось'}
        if(![WorkspaceCapture]::PostMessageW($h,$event[0],[IntPtr]$event[1],[IntPtr](($event[3] -shl 16) -bor $event[2]))){throw 'Ошибка переноса вкладки'}
        Start-Sleep -Milliseconds 120
    }
    Start-Sleep -Milliseconds 450
}
if($StackTab -and !$FileTabs){$OrderTab=$true}
if($FileTabs -and ($DropIntoGroup -or $BlankPanes -or $PopoutTab -or $OrderTab -or $SplitTab -or $PinLinks -or $NewTab -or $Properties -or $LongProperties -or $EditProperty)){throw 'Запустите FileTabs отдельно'}
if($DropIntoGroup -and ($BlankPanes -or $PopoutTab -or $OrderTab -or $SplitTab -or $PinLinks -or $NewTab -or $Properties -or $LongProperties -or $EditProperty)){throw 'Запустите DropIntoGroup отдельно'}
if($BlankPanes -and ($PopoutTab -or $OrderTab -or $SplitTab -or $PinLinks -or $NewTab -or $Properties -or $LongProperties -or $EditProperty)){throw 'Запустите BlankPanes отдельно'}
if($PopoutTab -and ($OrderTab -or $SplitTab -or $PinLinks -or $NewTab -or $Properties -or $LongProperties -or $EditProperty)){throw 'Запустите PopoutTab отдельно'}
if($OrderTab -and ($SplitTab -or $PinLinks -or $NewTab -or $Properties -or $LongProperties -or $EditProperty)){throw 'Запустите OrderTab отдельно'}
if($SplitTab -and ($PinLinks -or $NewTab -or $Properties -or $LongProperties -or $EditProperty)){throw 'Запустите SplitTab отдельно'}
foreach($restore in @($false,$true)){
    if($restore -and !$FileTabs -and !$DropIntoGroup -and !$BlankPanes -and !$SplitTab -and !$OrderTab -and !$PopoutTab){break}
    $prefix=if($restore){'restored-'}else{''}
    $process=Start-Process -FilePath $exe -ArgumentList ('"'+$vault+'"') -Environment @{CK_SECOND='1';LOCALAPPDATA=$profilePath} -PassThru
    try {
        for($i=0;$i -lt 100;$i++){
            Start-Sleep -Milliseconds 100
            $process.Refresh()
            if($process.HasExited){throw 'Редактор завершился'}
            if([WorkspaceCapture]::Find($process.Id,'CheKakObs') -ne [IntPtr]::Zero){break}
        }
        Start-Sleep -Milliseconds 900
        $process.Refresh()
        $main=[WorkspaceCapture]::Find($process.Id,'CheKakObs')
        $h=$main
        if($h -eq [IntPtr]::Zero -or [Windows.Forms.Screen]::FromHandle($h).DeviceName -ne $second.DeviceName){throw 'Неверный экран'}
        $outer=New-Object 'WorkspaceCapture+Rect'
        $inner=New-Object 'WorkspaceCapture+Rect'
        $sizes=if(($FileWindow -or $PopoutTab) -and !$restore){0,1024,1600}else{1024,1600}
        foreach($size in $sizes){
            $width=if($size){$size}else{1024}
            if(($FileWindow -or $PopoutTab) -and $size){
                $title=if($FileWindow){'Доска.canvas — CheKakObs'}elseif($StandaloneTab -or $DragBetweenWindows -or $restore -or $size -eq 1600){'Новая вкладка — CheKakObs'}else{'Атлас.md — CheKakObs'}
                for($attempt=0;$attempt -lt 30;$attempt++){
                    $h=[WorkspaceCapture]::Find($process.Id,$title)
                    if($h -ne [IntPtr]::Zero){break}
                    Start-Sleep -Milliseconds 100
                }
                if($h -eq [IntPtr]::Zero -or $h -eq $main -or [Windows.Forms.Screen]::FromHandle($h).DeviceName -ne $second.DeviceName){throw "Нет отдельного окна $title на втором экране"}
            }
            if(![WorkspaceCapture]::GetWindowRect($h,[ref]$outer) -or ![WorkspaceCapture]::GetClientRect($h,[ref]$inner)){throw 'Размер окна'}
            if($FileWindow -and $restore -and $size -eq 1024 -and ($inner.Right -ne 1600 -or $inner.Bottom -ne 800)){throw "После перезапуска размер окна $($inner.Right) × $($inner.Bottom)"}
            $w=$width+$outer.Right-$outer.Left-$inner.Right
            $height=800+$outer.Bottom-$outer.Top-$inner.Bottom
            if($w -gt $area.Width -or $height -gt $area.Height){throw 'Недостаточно места'}
            if(![WorkspaceCapture]::MoveWindow($h,($area.X+($area.Width-$w)/2),($area.Y+($area.Height-$height)/2),$w,$height,$true)){throw 'Ошибка размера окна'}
            Start-Sleep -Milliseconds 1500
            if(![WorkspaceCapture]::GetClientRect($h,[ref]$inner) -or $inner.Right -ne $width -or $inner.Bottom -ne 800 -or [Windows.Forms.Screen]::FromHandle($h).Primary){throw 'Неверный размер или экран'}
            function Send-WorkspaceClick([int]$X,[int]$Y,[switch]$Closing){
                # These client coordinates are specific to the synthetic 96-DPI layout.
                if([WorkspaceCapture]::GetDpiForWindow($h) -ne 96 -or $process.HasExited -or ($h -ne $main -and [WorkspaceCapture]::Find($process.Id,$title) -ne $h) -or [Windows.Forms.Screen]::FromHandle($h).DeviceName -ne $second.DeviceName){throw 'Ожидалось тестовое окно при 96 DPI'}
                $position=[IntPtr](($Y -shl 16) -bor $X)
                foreach($message in 0x200,0x201,0x202){
                    $buttons=[IntPtr][int]($message -eq 0x201)
                    if(![WorkspaceCapture]::PostMessageW($h,$message,$buttons,$position)){throw "Щелчок в окне теста ($X, $Y)"}
                    Start-Sleep -Milliseconds 80
                }
                if($Closing){Start-Sleep -Milliseconds 500;return}
                # Clear hover on the clicked button without moving the system cursor.
                if(![WorkspaceCapture]::PostMessageW($h,0x200,[IntPtr]::Zero,[IntPtr]((700 -shl 16) -bor 462))){throw 'Не удалось убрать наведение'}
                Start-Sleep -Milliseconds 500
            }
            if(!$size -and ($StandaloneTab -or $DragBetweenWindows)){
                Send-WorkspaceClick 743 20
                Send-WorkspaceClick 710 20
                Send-WorkspaceClick 819 113
                if($DragBetweenWindows){
                    Send-WorkspaceClick 766 62
                    Send-WorkspaceClick 823 191
                    Move-WorkspaceTab
                }
                continue
            }
            if(!$size -and $FileWindow){Send-WorkspaceClick 82 90;Send-WorkspaceClick 876 20;continue}
            if(!$size){Send-WorkspaceClick 766 62;Send-WorkspaceClick 823 191;continue}
            if(!$restore -and $width -eq 1024){
                if($PopoutTab -and !$StandaloneTab -and !$DragBetweenWindows){Send-WorkspaceClick 817 27}
                if($SharedFile){
                    Send-WorkspaceClick 82 90
                    Send-WorkspaceClick 940 20
                    if($Down){Send-WorkspaceClick 823 113}else{Send-WorkspaceClick 823 74}
                    if($FourGroups){
                        if($Down){
                            Send-WorkspaceClick 940 20
                            Send-WorkspaceClick 823 74
                            Send-WorkspaceClick 811 635
                            Send-WorkspaceClick 940 407
                            Send-WorkspaceClick 823 74
                        }else{
                            Send-WorkspaceClick 567 20
                            Send-WorkspaceClick 823 113
                            Send-WorkspaceClick 817 330
                            Send-WorkspaceClick 940 20
                            Send-WorkspaceClick 823 113
                        }
                        if($GridDrag){
                            # Move Atlas from the unfocused primary strip behind the
                            # bottom-right Canvas. Merge the remaining two inactive
                            # single-tab branches without activating either first.
                            Move-WorkspaceHeader 316 718 20 406
                            # Selecting Atlas brings back the right sidebar.
                            if($GridReader){Send-WorkspaceClick 734 449}
                            if($GridStart){Send-WorkspaceClick 743 406}
                            if($Down){Move-WorkspaceHeader 587 320 20 406}
                            else{Move-WorkspaceHeader 326 678 406 20}
                            # With Canvas active, switch only the lower-right note to reading.
                            if($GridHeader){Send-WorkspaceClick 964 449}
                        }
                        if($ResizeGroups){
                            # Drag the first nested divider, leaving the root and sibling at 50%.
                            $x=if($Down){653}else{433}
                            $y=if($Down){220}else{384}
                            foreach($event in @(@(0x200,0,0),@(0x201,1,0),@(0x200,1,15),@(0x200,1,74),@(0x202,0,74))){
                                if($process.HasExited -or [WorkspaceCapture]::Find($process.Id,'CheKakObs') -ne $h -or [Windows.Forms.Screen]::FromHandle($h).DeviceName -ne $second.DeviceName -or [WorkspaceCapture]::GetDpiForWindow($h) -ne 96){throw 'Окно теста изменилось'}
                                $dx=if($Down){$x+$event[2]}else{$x}
                                $dy=if($Down){$y}else{$y+$event[2]}
                                if(![WorkspaceCapture]::PostMessageW($h,$event[0],[IntPtr]$event[1],[IntPtr](($dy -shl 16) -bor $dx))){throw 'Ошибка перемещения разделителя'}
                                Start-Sleep -Milliseconds 120
                            }
                            Start-Sleep -Milliseconds 500
                        }
                    }
                }elseif($FileTabs -and !$FileWindow){
                    Send-WorkspaceClick 82 90
                    Send-WorkspaceClick 82 120
                    Send-WorkspaceClick 82 60
                    Move-WorkspaceHeader 456 328 20
                    if($StackTab){Send-WorkspaceClick 766 62;Send-WorkspaceClick 819 152}
                    if($StackDrag){Move-WorkspaceHeader 779 290 150}
                    if($FileGroups){
                        Send-WorkspaceClick 766 62
                        Send-WorkspaceClick 822 230
                        Start-Sleep -Milliseconds 400
                        Move-WorkspaceHeader 348 552 20
                        if($TwoFiles){
                            Send-WorkspaceClick 427 20
                            Start-Sleep -Milliseconds 650
                            if($OnlyFiles){
                                Send-WorkspaceClick 758 20
                                Send-WorkspaceClick 309 20
                                Send-WorkspaceClick 393 20
                                Send-WorkspaceClick 1002 20
                                Start-Sleep -Milliseconds 450
                            }
                        }
                    }
                }
                if($DropIntoGroup){
                    Send-WorkspaceClick 766 62
                    Send-WorkspaceClick 822 230
                    Send-WorkspaceClick 93 330
                    Send-WorkspaceClick 508 62
                    Send-WorkspaceClick 823 191
                    Move-WorkspaceTab
                    Start-Sleep -Milliseconds 500
                }
                if($BlankPanes){
                    Send-WorkspaceClick 743 20
                    Send-WorkspaceClick 710 20
                    if($Down){Send-WorkspaceClick 819 191}else{Send-WorkspaceClick 819 152}
                }
                if($SplitTab){Send-WorkspaceClick 766 62; Send-WorkspaceClick 822 230; Send-WorkspaceClick 673 20}
                if($PinLinks){
                    Send-WorkspaceClick 870 20
                    Send-WorkspaceClick 837 68
                }
                if($Properties -or $EditProperty -or $LongProperties){Send-WorkspaceClick 385 109}
                if($EditProperty){Send-WorkspaceClick 488 140}
                if($NewTab){Send-WorkspaceClick 743 20}
                if($OrderTab){
                    Send-WorkspaceClick 93 330
                    Send-WorkspaceClick 743 20
                    # Drag the blank left onto the second Markdown tab in this window only.
                    foreach($event in @(@(0x200,0,600),@(0x201,1,600),@(0x200,1,580),@(0x200,1,492),@(0x202,0,492))){
                        if($process.HasExited -or $process.MainWindowHandle -ne $h -or [Windows.Forms.Screen]::FromHandle($h).DeviceName -ne $second.DeviceName){throw 'Окно теста изменилось'}
                        if(![WorkspaceCapture]::PostMessageW($h,$event[0],[IntPtr]$event[1],[IntPtr]((20 -shl 16) -bor $event[2]))){throw 'Не удалось передать движение'}
                        Start-Sleep -Milliseconds 120
                    }
                    if(![WorkspaceCapture]::PostMessageW($h,0x200,[IntPtr]::Zero,[IntPtr]((700 -shl 16) -bor 462))){throw 'Не удалось убрать наведение'}
                    Start-Sleep -Milliseconds 450
                    if($StackTab){Send-WorkspaceClick 710 20;Send-WorkspaceClick 819 74}
                }
            }
            if($GridMedia){Start-Sleep -Milliseconds 650}
            $bitmap=[Drawing.Bitmap]::new($width,800)
            $g=[Drawing.Graphics]::FromImage($bitmap)
            $dc=$g.GetHdc()
            try {
                if(![WorkspaceCapture]::PrintWindow($h,$dc,3)){throw 'Ошибка снимка'}
            } finally {$g.ReleaseHdc($dc);$g.Dispose()}
            try {$bitmap.Save((Join-Path $dir "$prefix$width.png"),[Drawing.Imaging.ImageFormat]::Png)} finally {$bitmap.Dispose()}
            [pscustomobject]@{restore=$restore;width=$width;height=800;newTab=[bool]$NewTab;fileTabs=[bool]$FileTabs;fileGroups=[bool]$FileGroups;twoFiles=[bool]$TwoFiles;onlyFiles=[bool]$OnlyFiles;fileWindow=[bool]$FileWindow;returnFile=[bool]$ReturnFile;sharedFile=[bool]$SharedFile;fourGroups=[bool]$FourGroups;resizeGroups=[bool]$ResizeGroups;gridDrag=[bool]$GridDrag;gridReader=[bool]$GridReader;gridHeader=[bool]$GridHeader;gridMedia=[bool]$GridMedia;gridStart=[bool]$GridStart;dropIntoGroup=[bool]$DropIntoGroup;blankPanes=[bool]$BlankPanes;down=[bool]$Down;splitTab=[bool]$SplitTab;orderTab=[bool]$OrderTab;stackTab=[bool]$StackTab;stackDrag=[bool]$StackDrag;beforeNote=[bool]$DropBeforeNote;dragBetweenWindows=[bool]$DragBetweenWindows;standalone=[bool]$StandaloneTab;create=[bool]$CreateInWindow;popoutTab=[bool]$PopoutTab;properties=[bool]($Properties -or $EditProperty -or $LongProperties);editProperty=[bool]$EditProperty;longProperties=[bool]$LongProperties;pinLinks=[bool]$PinLinks;light=[bool]$Light;dpi=[WorkspaceCapture]::GetDpiForWindow($h);display=$second.DeviceName;sha256=(Get-FileHash $exe).Hash}|Export-Csv (Join-Path $dir 'windows.csv') -Append
        }
        # Keep the new tab selected in the right pane while focusing the left note.
        if($SplitTab -and !$restore){Send-WorkspaceClick 328 20}
        if($FileWindow -and $restore){
            if($ReturnFile){Move-WorkspaceTab}else{Send-WorkspaceClick 1480 20 -Closing}
            if([WorkspaceCapture]::Find($process.Id,$title) -ne [IntPtr]::Zero){throw 'Вкладка не вернулась в основное окно'}
        }
        if($PopoutTab -and $restore){
            if($CreateInWindow){Send-WorkspaceClick 625 156}else{Send-WorkspaceClick 651 315}
            if([WorkspaceCapture]::Find($process.Id,"$expectedNote — CheKakObs") -ne $h){throw 'Результат не открылся в этом окне'}
        }
    } finally {
        if(!$process.HasExited){$rootWindow=[WorkspaceCapture]::Find($process.Id,'CheKakObs')
            if($rootWindow -ne [IntPtr]::Zero){$null=[WorkspaceCapture]::PostMessageW($rootWindow,0x10,[IntPtr]::Zero,[IntPtr]::Zero)}else{$null=$process.CloseMainWindow()}
            if(!$process.WaitForExit(10000)){throw 'Окно не закрылось'}}
    }
    $created=''
    if($restore -and $CreateInWindow){
        $created=Join-Path $vault $expectedNote
        if((Get-Item -LiteralPath $created).Length -ne 0){throw 'Ожидалась пустая заметка'}
    }
    if((Get-WorkspaceHashes $created) -ne $before){throw 'Изменены данные'}
    if($FileTabs -or $DropIntoGroup -or $BlankPanes -or $PinLinks -or $NewTab -or $SplitTab -or $OrderTab -or $PopoutTab){
        $layouts=@(Get-ChildItem -LiteralPath (Join-Path $profilePath 'CheKakObs/layouts') -Recurse -Filter settings.json -File)
        if($layouts.Count -ne 1){throw 'Ожидалась одна раскладка тестового хранилища'}
        $last=(Get-Content -LiteralPath $layouts[0].FullName -Raw | ConvertFrom-Json).last
        if($PinLinks -and ($last.link_pin -ne 'Атлас.md' -or $last.right_tab -ne 'backlinks')){throw 'Не закреплены обратные ссылки Атласа'}
        if($OnlyFiles -and (!$last.split -or $last.tabs.Count -or $last.empty_tabs.Count -or $last.split.empty_tabs.Count -or $last.split.other.Count -or $last.split.current.Count)){throw 'В группах должны остаться только вложения'}
        if($FileWindow){
            if($ReturnFile -and $restore -and ($last.file_slots.Count -ne 1 -or $last.file_slots[0][0] -ne 'Доска.canvas' -or $last.file_slots[0][1] -ne 0 -or $last.tabs[0].path -ne 'Атлас.md')){throw 'Холст должен вернуться перед Атласом'}
            if(!$last.boards[0].active -or (!$restore -and $last.file_windows.'Доска.canvas'.size[0] -ne 1600) -or ($restore -and $last.file_windows)){throw 'Проверьте положение отдельного окна и возврат холста'}
        }elseif($GridDrag){
            $branch=$last.grid.branches[0]
            if($last.grid.order.Count -ne 3 -or $last.grid.branches.Count -ne 1 -or $branch[0] -ne 1 -or $branch[1].down -eq [bool]$Down -or $last.split.down -ne [bool]$Down -or !$last.split.second_active){throw 'После переноса должны остаться три группы'}
            if($last.tabs.Count -ne 1 -or $branch[1].selected -ne 'Атлас.md' -or $branch[1].other[0].path -ne 'Атлас.md' -or $branch[1].file_slots[0][0] -ne 'Доска.canvas' -or $branch[1].file_slots[0][1] -ne 0){throw 'Атлас должен находиться после холста в третьей группе'}
            if(($GridReader -or $GridHeader) -and (!$branch[1].reading -or !$branch[1].other[0].reading)){throw 'После переноса не сохранился режим чтения Атласа'}
            if($GridStart -and ($branch[1].empty_tabs.Count -ne 1 -or !$branch[1].empty_tabs[0])){throw 'После переноса должна быть выбрана новая вкладка'}
            if($last.boards.Count -ne 1 -or !$last.boards[0].active -or $last.split.selected_file -ne 'Доска.canvas' -or $last.split.shared.Count -ne 1){throw 'После объединения должно остаться по одному виду холста в каждой группе'}
        }elseif($SharedFile){
            if($FourGroups){
                if($last.grid.order.Count -ne 4 -or $last.grid.branches.Count -ne 2 -or !$last.split.second_active){throw 'Ожидались четыре группы и фокус во второй'}
                if($ResizeGroups){
                    $ratio=$last.grid.branches[0][1].ratio
                    if($ratio -lt 585 -or $ratio -gt 610 -or $last.grid.branches[1][1].ratio -ne 500 -or $last.split.ratio -ne 500){throw "Неверная пропорция вложенной группы $ratio"}
                    if(!$restore){$savedRatio=$ratio}elseif($ratio -ne $savedRatio){throw 'Положение разделителя изменилось при восстановлении'}
                }
                for($b=0;$b -lt 2;$b++){
                    $branch=$last.grid.branches[$b]
                    if($branch[0] -ne $b -or $branch[1].down -eq [bool]$Down -or $branch[1].selected_file -ne 'Доска.canvas'){throw "Не восстановлена вложенная группа $b"}
                }
            }
            if($last.boards.Count -ne 1 -or !$last.boards[0].active -or $last.split.shared.Count -ne 1 -or $last.split.shared[0].board.path -ne 'Доска.canvas' -or $last.split.selected_file -ne 'Доска.canvas' -or $last.split.down -ne [bool]$Down -or $last.file_slots[0][0] -ne 'Доска.canvas' -or $last.split.file_slots[0][0] -ne 'Доска.canvas'){throw 'Ожидался один холст в двух группах'}
        }elseif($TwoFiles){
            if($last.split.second_active -or $last.split.selected_file -ne 'Доска.canvas' -or !$last.bases[0].active -or $last.boards[0].active -or $last.split.file_slots[0][0] -ne 'Доска.canvas' -or $last.file_slots[0][0] -ne 'Реестр.base'){throw 'Ожидалась активная база слева и видимый холст справа'}
        }elseif($FileGroups){
            if(!$last.split.second_active -or $last.split.selected -ne 'Атлас.md' -or $last.split.current[0] -ne 'Атлас.md' -or !$last.boards[0].active -or $last.file_slots.Count -ne 1 -or $last.file_slots[0][0] -ne 'Доска.canvas' -or $last.file_slots[0][1] -ne 0 -or $last.split.file_slots.Count -ne 1 -or $last.split.file_slots[0][0] -ne 'Реестр.base' -or $last.split.file_slots[0][1] -ne 1){throw 'Ожидался холст справа перед Атласом, база слева после Атласа'}
        }elseif($FileTabs){
            if($last.tabs.Count -ne 1 -or $last.tabs[0].path -ne 'Атлас.md' -or $last.boards.Count -ne 1 -or $last.bases.Count -ne 1 -or $last.file_slots.Count -ne 2){throw 'Ожидались три вкладки'}
            $order = ($last.file_slots | ForEach-Object { "$($_[0])=$($_[1])" }) -join ','
            $expected = if($StackDrag){'Реестр.base=0,Доска.canvas=0'}else{'Доска.canvas=0,Реестр.base=1'}
            if($order -ne $expected){throw "Ожидался порядок $expected. Получен $order"}
        }
        if($DropIntoGroup -and (!$last.split.second_active -or $last.tabs.Count -ne 2 -or $last.tabs[$last.active].path -ne 'Отчёт.md' -or ($last.split.current -join '|') -ne 'Отчёт.md|Атлас.md' -or $last.split.other.Count -ne 1 -or $last.split.selected -ne 'Атлас.md' -or $last.tabs[0].detached -or $last.tabs[1].detached)){throw 'Ожидался Отчёт перед Атласом в правой группе'}
        if($BlankPanes -and (!$last.split -or $last.tabs.Count -or $last.split.current.Count -or $last.split.other.Count -or $last.split.selected -or $last.split.down -ne [bool]$Down -or $last.empty_tabs.Count -ne 1 -or !$last.empty_tabs[0] -or $last.split.empty_tabs.Count -ne 1 -or !$last.split.empty_tabs[0])){throw 'Ожидались две группы без заметок с одной пустой вкладкой в каждой'}
        if($SplitTab -and ($last.split.second_active -or $last.split.empty_tabs.Count -ne 1 -or !$last.split.empty_tabs[0] -or $last.empty_tabs.Count -ne 0)){throw 'Не открылась пустая вкладка справа'}
        if($StandaloneTab -and !$restore -and ($last.tabs[0].detached -or $last.empty_tabs.Count -or $last.blank_windows.Count -ne 1 -or $last.blank_windows[0].tabs.Count -ne 1 -or !$last.blank_windows[0].tabs[0] -or !$last.blank_windows[0].window)){throw 'Не сохранилось окно без заметки'}
        if($PopoutTab -and !$StandaloneTab -and !$restore -and ($last.blank_windows -or $last.empty_tabs.Count -or !$last.tabs[0].detached -or $last.window_blanks.'0'.Count -ne 1 -or !$last.window_blanks.'0'[0])){throw 'Отдельное окно не сохранило пустую вкладку'}
        if($PopoutTab -and $restore -and ($last.tabs.Count -ne 2 -or $last.tabs[1].path -ne $expectedNote -or !$last.tabs[1].detached -or $last.blank_windows -or ($StandaloneTab -and $last.tabs[0].detached) -or (!$StandaloneTab -and $last.tabs[0].window_tab -ne 1) -or $last.tabs[1].window_tab -ne 1 -or $last.window_blanks)){throw 'Неверная группа после выбора заметки'}
        if($DragBetweenWindows -and !$DropBeforeNote -and ($last.window_slots -or ($restore -and ($last.tabs[0].window_order -ne 0 -or $last.tabs[1].window_order -ne 1)))){throw 'При отпускании вне ряда ожидалась вставка в конец'}
        if($DropBeforeNote -and !$restore -and ($last.window_slots.'0'.Count -ne 1 -or $last.window_slots.'0'[0] -ne 0)){throw 'Вкладка не перед Атласом'}
        if($DropBeforeNote -and $restore -and ($last.window_slots -or $last.tabs[1].window_order -ne 0 -or $last.tabs[0].window_order -ne 1)){throw 'Заметка не заняла позицию пустой вкладки'}
        if($StackTab -and !$last.stacked){throw 'Стопка не сохранилась'}
        if($OrderTab -and ($last.tabs.Count -ne 2 -or $last.tabs[1].path -ne 'Отчёт.md' -or $last.empty_tabs.Count -ne 1 -or !$last.empty_tabs[0] -or $last.empty_slots.Count -ne 1 -or $last.empty_slots[0] -ne 1)){throw 'Неверное место пустой вкладки'}
        if($NewTab -and ($last.empty_tabs.Count -ne 1 -or !$last.empty_tabs[0])){throw 'Не открылась пустая вкладка'}
    }
}
Get-Content (Join-Path $dir 'windows.csv')
