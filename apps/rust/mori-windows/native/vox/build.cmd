@echo off
setlocal
call "%~1\VC\Auxiliary\Build\vcvars64.bat" >nul
if errorlevel 1 exit /b 1
set "PATH=%~1\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin;%~1\Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja;%PATH%"
cmake -S "%~2" -B "%~3" -G Ninja -DTREE:PATH="%~4" -DMORI_AVX2=%~5 -DCMAKE_BUILD_TYPE=Release
if errorlevel 1 exit /b 1
cmake --build "%~3" --target MoriVox --parallel 6
exit /b %ERRORLEVEL%
