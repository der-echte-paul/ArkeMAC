-- Keep one unprivileged script alive only while processing this selection.
-- macOS manages authentication for successive calls within this script.
use framework "Foundation"
use scripting additions
on run argv
    set helper to item 1 of argv
    set inputStream to current application's NSFileHandle's fileHandleWithStandardInput()
    set outputStream to current application's NSFileHandle's fileHandleWithStandardOutput()
    repeat
        set header to inputStream's readDataOfLength:8
        if (header's |length|() as integer) is 0 then exit repeat
        set n to (current application's NSString's alloc()'s initWithData:header encoding:4) as integer
        set payload to inputStream's readDataOfLength:n
        set fields to current application's NSJSONSerialization's JSONObjectWithData:payload options:0 |error|:(missing value)
        set {promptText, verb, sourcePath, targetPath} to fields as list
        set cmd to "/usr/bin/osascript -e " & quoted form of helper & " " & quoted form of verb & " " & quoted form of sourcePath & " " & quoted form of targetPath
        try
            set reply to do shell script cmd with prompt promptText with administrator privileges
        on error messageText number codeNumber
            if codeNumber is -128 then
                set reply to "cancel"
            else
                set reply to "error " & messageText
            end if
        end try
        set encoded to current application's NSJSONSerialization's dataWithJSONObject:{reply} options:0 |error|:(missing value)
        outputStream's writeData:encoded
        outputStream's writeData:((current application's NSString's stringWithString:linefeed)'s dataUsingEncoding:4)
    end repeat
end run
