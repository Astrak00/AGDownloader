package files

import (
	"encoding/json"
	"fmt"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strings"
	"sync"

	errorlog "github.com/Astrak00/AGDownloader/errorlog"
	types "github.com/Astrak00/AGDownloader/types"
)

// maxSectionNameLength is the maximum length in bytes of the name of a section. File systems usually allow 255
const maxSectionNameLength = 200

// maxListingRequests limits the courses listed at the same time
const maxListingRequests = 16

// ListAllResources returns all the files to download, and the errors of the courses that could not be listed
func ListAllResources(courses []types.Course, userToken string, dirPath string, includeMap types.FileIncludeExcludeMap, excludeMap types.FileIncludeExcludeMap, errLogger *errorlog.ErrorLogger) ([]types.FileStore, []error) {
	// Each goroutine writes only to the index of its course
	filesByCourse := make([][]types.FileStore, len(courses))
	errs := make([]error, len(courses))

	var wg sync.WaitGroup
	semaphore := make(chan struct{}, maxListingRequests)
	for i, courseItem := range courses {
		wg.Add(1)
		go func(i int, courseItem types.Course) {
			defer wg.Done()
			semaphore <- struct{}{}
			defer func() { <-semaphore }()
			filesByCourse[i], errs[i] = processCourse(courseItem, userToken, dirPath, includeMap, excludeMap, errLogger)
		}(i, courseItem)
	}
	wg.Wait()

	files := slices.Concat(filesByCourse...)
	makePathsUnique(files)
	return files, slices.DeleteFunc(errs, func(err error) bool { return err == nil })
}

// makePathsUnique avoids that files with the same name in the same section overwrite each other.
// The first one keeps its path and the others are saved in a folder with the name of their resource
func makePathsUnique(files []types.FileStore) {
	// The default file systems of macOS and Windows do not distinguish between upper and lower case
	pathKey := strings.ToLower
	original := make(map[string]struct{}, len(files))
	for _, file := range files {
		original[pathKey(file.Dir)] = struct{}{}
	}
	used := make(map[string]struct{}, len(files))
	reserve := func(path string) bool {
		key := pathKey(path)
		if _, exists := used[key]; exists {
			return false
		}
		used[key] = struct{}{}
		return true
	}

	for i := range files {
		file := &files[i]
		if reserve(file.Dir) {
			continue
		}
		folder, name := filepath.Split(file.Dir)
		moduleName := strings.Join(strings.Fields(strings.ReplaceAll(file.ModuleName, "/", "-")), " ")
		moduleFolder := filepath.Join(folder, sanitizePath(moduleName))
		// The resource usually has the name of its file, and a folder can't have the same path as a file
		if _, isFile := original[pathKey(moduleFolder)]; !isFile && moduleName != "." && moduleName != ".." {
			folder = moduleFolder
		}
		path := filepath.Join(folder, name)
		ext := filepath.Ext(name)
		for n := 2; !reserve(path); n++ {
			path = filepath.Join(folder, fmt.Sprintf("%s (%d)%s", strings.TrimSuffix(name, ext), n, ext))
		}
		file.Dir = path
	}
}

// Parses the course for available files and returns the ones to be downloaded
func processCourse(course types.Course, userToken string, dirPath string, includeMap types.FileIncludeExcludeMap, excludeMap types.FileIncludeExcludeMap, errLogger *errorlog.ErrorLogger) ([]types.FileStore, error) {
	files, links, err := getCourseContent(userToken, course.ID)
	if err != nil {
		// Log error to file
		if errLogger != nil {
			errLogger.LogErrorWithDetails(
				errorlog.ErrorTypeCourseContent,
				fmt.Sprintf("Failed to get content for course: %s", course.Name),
				err,
				map[string]string{
					"course_id":   course.ID,
					"course_name": course.Name,
				},
			)
		}
		// If there's an error, we skip processing this course and move on to the next one
		return nil, fmt.Errorf("error getting content of course %s: %w", course.Name, err)
	}

	// Replace the "/" in the course name to avoid creating subdirectories
	courseName := strings.ReplaceAll(course.Name, "/", "-")
	filesToDownload := catalogFiles(courseName, userToken, files, dirPath, includeMap, excludeMap)
	if len(links) > 0 && shouldDownload(linksFileName, includeMap, excludeMap) {
		// It is the last one, so a course file with the same name keeps its path
		filesToDownload = append(filesToDownload, linksFile(course.Name, links, filepath.Join(dirPath, courseName)))
	}
	return filesToDownload, nil
}

func sanitizePath(path string) string {
	if runtime.GOOS == "windows" {
		invalidChars := []string{"<", ">", ":", "\"", "\\", "|", "?", "*"}
		for _, char := range invalidChars {
			path = strings.ReplaceAll(path, char, "_")
		}
		path = regexp.MustCompile(`\s*_\s*`).ReplaceAllString(path, "_")
		path = regexp.MustCompile(`\s+`).ReplaceAllString(path, "_")
		path = strings.TrimSpace(path)
		path = strings.Trim(path, ".")
	}
	return path
}

// Parses the course and returns the files of type "file" and the links to other web pages
// Fetches the course content from the moodle API
// Scrapes the file names, urls and types with regex
func getCourseContent(token, courseID string) ([]types.File, []link, error) {
	url := fmt.Sprintf("https://%s%s?wstoken=%s&wsfunction=core_course_get_contents&moodlewsrestformat=json&courseid=%s", types.Domain, types.Webservice, token, courseID)
	// Get the json from the URL
	jsonData, err := types.GetJson(url)
	if err != nil {
		return nil, nil, err
	}

	// Parse the json
	var courseParsed types.WebCourse
	err = json.Unmarshal(jsonData, &courseParsed)
	if err != nil {
		return nil, nil, fmt.Errorf("error parsing the course content: %w", err)
	}

	// Get the names, urls and types of the files
	filesPresentInCourse := make([]types.File, 0)
	var links []link
	for _, course := range courseParsed {
		if len(course.Modules) == 0 {
			continue
		}

		// get section name
		sectionName := course.Name

		if sectionName == "General" {
			// save it without section
			sectionName = ""
		}

		if strings.HasPrefix(sectionName, "Topic ") || strings.HasPrefix(sectionName, "Tema ") { // TODO: use one or the other depending on the current language
			// the section has a generic name, search the name in the summary
			// or keep the generic one if there is no summary, or it is a text too long to be the name of a folder
			if summary := removeTags(course.Summary); summary != "" && len(summary) <= maxSectionNameLength {
				sectionName = summary
			}
		}

		if runtime.GOOS == "windows" {
			sectionName = sanitizePath(sectionName)
		}

		for _, module := range course.Modules {
			for _, content := range module.Contents {

				switch content.Type {
				case "file":
					fileName := content.Filename
					if runtime.GOOS == "windows" {
						fileName = sanitizePath(fileName)
					}
					filesPresentInCourse = append(filesPresentInCourse, types.File{
						FileName:     filepath.Join(sectionName, fileName),
						FileURL:      content.Fileurl,
						ModuleName:   module.Name,
						Size:         content.Filesize,
						TimeModified: content.Timemodified,
					})
				case "url":
					links = append(links, link{section: course.Name, name: module.Name, url: content.Fileurl})
				default:
					continue
				}
			}
		}
	}

	return filesPresentInCourse, links, nil
}

func removeTags(s string) string {
	// Remove tags from a string using a more efficient approach

	s = strings.ReplaceAll(s, "&nbsp;", " ") // remove &nsbp

	var result []rune
	inTag := false
	for _, r := range s {
		switch {
		case r == '<':
			inTag = true
		case r == '>':
			inTag = false
		case r == '\n' || r == '\t' || r == '\r':
			continue
		default:
			if !inTag {
				result = append(result, r)
			}
		}
	}
	return strings.Trim(string(result), " ")
}

// Formats the files to be downloaded, adding the course name and the token
func catalogFiles(courseName string, token string, files []types.File, dirPath string, includeMap types.FileIncludeExcludeMap, excludeMap types.FileIncludeExcludeMap) []types.FileStore {
	filesToDownload := make([]types.FileStore, 0, len(files))
	for _, file := range files {
		if !shouldDownload(file.FileName, includeMap, excludeMap) {
			continue
		}
		url := file.FileURL + "&token=" + token
		filePath := filepath.Join(dirPath, courseName, file.FileName)

		filesToDownload = append(filesToDownload, types.FileStore{
			FileName:     file.FileName,
			FileURL:      url,
			Dir:          filePath,
			ModuleName:   file.ModuleName,
			Size:         file.Size,
			TimeModified: file.TimeModified,
		})
	}
	return filesToDownload
}

// NewExtensionSet builds the set of extensions given by the user, accepting forms like "pdf", ".PDF" or "*.pdf"
func NewExtensionSet(extensions []string) types.FileIncludeExcludeMap {
	set := make(types.FileIncludeExcludeMap)
	for _, ext := range extensions {
		ext = strings.TrimLeft(strings.ToLower(strings.TrimSpace(ext)), "*.")
		if ext != "" {
			set[ext] = struct{}{}
		}
	}
	return set
}

// shouldDownload applies the extension filters. If there are included extensions, the excluded ones are ignored
func shouldDownload(fileName string, includeMap types.FileIncludeExcludeMap, excludeMap types.FileIncludeExcludeMap) bool {
	ext := strings.TrimPrefix(strings.ToLower(filepath.Ext(fileName)), ".")

	if len(includeMap) > 0 {
		_, included := includeMap[ext]
		return included
	}
	_, excluded := excludeMap[ext]
	return !excluded
}
