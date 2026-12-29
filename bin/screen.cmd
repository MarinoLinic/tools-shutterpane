@echo off
if exist "%~dp0..\runtime\python\python.exe" if exist "%~dp0..\engine\screen_tools.py" (
    "%~dp0..\runtime\python\python.exe" -X utf8 "%~dp0..\engine\screen_tools.py" %*
    exit /b %ERRORLEVEL%
)
py -3.12 -X utf8 "%~dp0..\screen_tools.py" %*
exit /b %ERRORLEVEL%
