#!/bin/bash
set -o pipefail

if [ "$#" -eq 0 ] || { [ "$#" -eq 1 ] && [ "$1" = "-nologo-" ]; }; then
    cl.exe "$@" 2>&1 | sed 's/^Compilador de optimización de C\/C++ de Microsoft (R) versión \([0-9.]*\) para \(.*\)/Microsoft (R) C\/C++ Optimizing Compiler Version \1 for \2/'
else
    exec cl.exe "$@"
fi
