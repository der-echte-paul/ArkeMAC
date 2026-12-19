on run argv
    set {promptText, helper, verb, sourcePath, targetPath} to argv
    set cmd to "/usr/bin/osascript -e " & quoted form of helper & " " & quoted form of verb & " " & quoted form of sourcePath & " " & quoted form of targetPath
    try
        return do shell script cmd with prompt promptText with administrator privileges
    on error number -128
        return "cancel"
    end try
end run
