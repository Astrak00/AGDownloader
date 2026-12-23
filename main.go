package main

import (
	"errors"
	"fmt"
	"log"
	"os"
	"os/signal"
	"path/filepath"
	"syscall"

	c "github.com/Astrak00/AGDownloader/courses"
	download "github.com/Astrak00/AGDownloader/download"
	errorlog "github.com/Astrak00/AGDownloader/errorlog"
	"github.com/Astrak00/AGDownloader/files"
	prog_args "github.com/Astrak00/AGDownloader/prog_args"
	token "github.com/Astrak00/AGDownloader/token"
	types "github.com/Astrak00/AGDownloader/types"
	u "github.com/Astrak00/AGDownloader/user"
	webui "github.com/Astrak00/AGDownloader/webUI"
	"github.com/fatih/color"
)

const maxUserInfoRetries = 3

func main() {
	os.Exit(run())
}

// run returns the exit code of the program, 1 if any course or file could not be found or downloaded
func run() int {
	// Set up global signal handling
	go func() {
		sigChan := make(chan os.Signal, 1)
		signal.Notify(sigChan, os.Interrupt, syscall.SIGTERM)
		<-sigChan
		fmt.Println("\nReceived interrupt signal, exiting...")
		os.Exit(0)
	}()

	// Parse the flags to get the language, user token, the path to save the downloaded files, maxGoroutines and courses list to download
	arguments := prog_args.ParseCLIArgs()

	// Attribution of the program creator
	color.Cyan("Program created by Astrak00 to download files from Aula Global at UC3M\n")

	// In case the user has not provided a token though the cli, we try to obtain it from a file or ask the user for it
	isSavedToken := false
	if arguments.UserToken == "" {
		arguments.UserToken, isSavedToken = token.ObtainToken()
		if arguments.UserToken == "" {
			log.Fatalln("Could not obtain the token from the cookie")
		}
	}

	// If there are missing arguments, we prompt the user for them
	if !arguments.CheckAllAsigned() {
		arguments = prog_args.PromptMissingArgs(arguments)
	}

	savePath, err := filepath.Abs(arguments.DirPath)
	if err != nil {
		savePath = arguments.DirPath
	}
	color.Green("Saving files to: %s\n", savePath)

	includeMap := files.NewExtensionSet(arguments.IncludedExtensions)
	excludeMap := files.NewExtensionSet(arguments.ExcludedExtensions)

	// Initialize error logger
	errLogger, err := errorlog.New(arguments.DirPath)
	if err != nil {
		log.Printf("Warning: Failed to initialize error logger: %v\n", err)
		log.Println("Continuing without error logging...")
		errLogger = nil
	} else {
		defer func() {
			if errLogger != nil {
				errCount := errLogger.GetErrorCount()
				if errCount > 0 {
					color.Yellow("\nTotal errors logged: %d\n", errCount)
					color.Yellow("Error log saved to: %s\n", errLogger.GetLogFilePath())
				}
				errLogger.Close()
			}
		}()
	}

	// Obtain the courses the user is enrolled in
	courses, err := fetchCourses(arguments)
	if errors.Is(err, types.ErrInvalidToken) && isSavedToken {
		color.Yellow("The saved token is no longer valid, a new one is needed\n")
		arguments.UserToken = token.RequestToken()
		if arguments.UserToken == "" {
			log.Fatalln("Could not obtain a new token from the cookie")
		}
		courses, err = fetchCourses(arguments)
	}
	if err != nil {
		log.Fatalf("Error getting courses: %v\n", err)
	}

	// Let the user select the courses to download, unless they are in the arguments
	var coursesList []types.Course
	if arguments.WebUI {
		coursesList = webui.ShowCourseWeb(courses)
	} else {
		coursesList = c.SelectCoursesInteractive(arguments.Language, arguments.CoursesList, courses)
	}

	if len(coursesList) == 0 {
		color.Yellow("No courses selected\n")
		if len(arguments.CoursesList) > 0 {
			return 1 // The courses in the arguments were not found
		}
		return 0
	}

	// List all the resources to download
	fmt.Println("Looking for files in the selected courses...")
	filesToDownload, listErrors := files.ListAllResources(coursesList, arguments.UserToken, arguments.DirPath, includeMap, excludeMap, errLogger)
	for _, err := range listErrors {
		fmt.Println("Error:", err)
	}

	// Download all the files
	failedFiles := download.DownloadFiles(filesToDownload, arguments.MaxGoroutines, arguments.Force, arguments.CounterMB, errLogger)
	if failedFiles > 0 || len(listErrors) > 0 {
		return 1
	}
	return 0
}

// fetchCourses obtains the courses of the user, using the API selected in the arguments
func fetchCourses(arguments types.ProgramArgs) (types.Courses, error) {
	if arguments.Timeline {
		// Use timeline API to get all courses (current, past, and future if available)
		return c.GetCoursesByTimeline(arguments.UserToken, arguments.Language)
	}

	// The standard API needs the userID
	user, err := getUserInfoWithRetries(arguments.UserToken)
	if err != nil {
		return nil, err
	}
	return c.GetCourses(arguments.UserToken, user.UserID, arguments.Language)
}

// getUserInfoWithRetries retries temporary errors. A rejected token is not retried, as it will not become valid
func getUserInfoWithRetries(userToken string) (types.UserInfo, error) {
	user, err := u.GetUserInfo(userToken)
	for attempt := 1; attempt <= maxUserInfoRetries && err != nil && !errors.Is(err, types.ErrInvalidToken); attempt++ {
		log.Printf("Error getting user info: %v\nTrying again. Attempt %d/%d", err, attempt, maxUserInfoRetries)
		user, err = u.GetUserInfo(userToken)
	}
	return user, err
}
