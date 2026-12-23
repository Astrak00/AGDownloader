package prog_args

import (
	"fmt"
	"log"
	"os"
	"regexp"
	"strconv"
	"strings"

	types "github.com/Astrak00/AGDownloader/types"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/spf13/pflag"
)

func tokenValidator(s string) error {
	// Token should be a string of more than 20 characters, that matches the regular expression
	if s != "" && len(s) > 20 && regexp.MustCompile(`[a-zA-Z0-9]{20,}`).MatchString(s) {
		return nil
	}
	return fmt.Errorf("token is invalid")
}

/*
ParseCLIArgs parses the command-line arguments and returns a ProgramArgs struct.
It defines and processes the following flags:

-l: Language of the course names, either "ES" (Español) or "EN" (English). Default is "ES".

--token: Aula Global user security token 'aulaglobalmovil'.

--dir: Directory where the files will be saved.

--p: Number of simultaneous downloads. Default is types.DefaultConnections.

--fast: If set, as many simultaneous downloads as possible will be used, up to types.MaxConnections.

--courses: A list of course IDs or names to be downloaded, enclosed in quotes and separated by spaces. "all" downloads all courses.
It validates the token and adjusts the number of simultaneous downloads if the fast flag is set.

Returns a ProgramArgs struct containing the parsed values.
*/
func ParseCLIArgs() types.ProgramArgs {
	languageStr := pflag.String("l", "ES", "Language of the course names: ES (Español) or EN (English)")
	token := pflag.String("token", "", "Aula Global user security token 'aulaglobalmovil'")
	dir := pflag.String("dir", "", "Directory where you want to save the files")
	cores := pflag.Int("p", 0, fmt.Sprintf("Number of simultaneous downloads, up to %d (default %d)", types.MaxConnections, types.DefaultConnections))
	fast := pflag.Bool("fast", false, "Use as many simultaneous downloads as possible")
	webUI := pflag.Bool("web", false, "Select the courses using the web interface")
	timeline := pflag.Bool("timeline", false, "Fetch all courses (current, past, and future) using timeline classification API")
	include := pflag.StringSlice("include", []string{}, "Only download files with these extensions (e.g., pdf,pptx). Separate the extensions with commas")
	exclude := pflag.StringSlice("exclude", []string{}, "Do not download files with these extensions (e.g., mkv,mp4). Separate the extensions with commas")
	force := pflag.Bool("force", false, "Download again the files that are already in the directory")
	counterMB := pflag.Bool("counterMB", false, "Show the progress by the amount of data, in MB or GB, instead of by the number of files")
	var courses []string
	pflag.StringSliceVar(&courses, "courses", []string{}, "Ids or names of the courses to be downloaded, enclosed in \", separated by spaces. \n\"all\" downloads all courses")

	pflag.Parse()

	var language int
	switch strings.ToUpper(*languageStr) {
	case "ES":
		language = 1
	case "EN":
		language = 2
	default:
		log.Printf("Unknown language %q, using English. The options are ES and EN\n", *languageStr)
		language = 2
	}

	if *token != "" {
		if err := tokenValidator(*token); err != nil {
			log.Fatalf("Error getting courses: %v\n", err)
		}
	}

	if *fast {
		*cores = -1
	} else if *cores == 0 && *dir != "" {
		// With the directory there is nothing important left to ask
		*cores = types.DefaultConnections
	}

	return types.ProgramArgs{
		Language:           language,
		UserToken:          *token,
		DirPath:            *dir,
		MaxGoroutines:      *cores,
		CoursesList:        courses,
		WebUI:              *webUI,
		Timeline:           *timeline,
		IncludedExtensions: *include,
		ExcludedExtensions: *exclude,
		Force:              *force,
		CounterMB:          *counterMB,
	}
}

// Ask the user in an interactive way for the missing arguments.
// The user will be prompted for the directory path and the number of simultaneous downloads.
// Returns a ProgramArgs struct with the obtained values.
func PromptMissingArgs(arguments types.ProgramArgs) types.ProgramArgs {

	p := tea.NewProgram(initialModel(&arguments.DirPath, arguments.MaxGoroutines))

	finalModel, err := p.Run()
	if err != nil {
		log.Fatal(err)
	}

	if finalModel.(model).cancelled {
		os.Exit(0)
	}

	dirObtained := finalModel.(model).inputs[dirIota].Value()
	if dirObtained == "" {
		dirObtained = "."
	}

	coresInput := finalModel.(model).inputs[corIota].Value()
	coresObtained, err := strconv.Atoi(coresInput)
	if err != nil {
		log.Default().Printf("Invalid number of downloads: %v. Using %d instead", err, types.DefaultConnections)
		coresObtained = types.DefaultConnections
	}

	arguments.DirPath = dirObtained
	arguments.MaxGoroutines = coresObtained
	return arguments
}
